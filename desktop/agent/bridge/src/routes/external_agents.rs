//! `/api/external-agents/*` — chat with external ACP coding agents.

use std::convert::Infallible;

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
};
use futures::stream::Stream;
use serde::Serialize;
use tokio::sync::broadcast::error::RecvError;
use yuos_agent_protocol::{
    ErrorCode, ExternalAgentInfo, ExternalEvent, ExternalPermissionDecision, ExternalPermissionDetails,
    ExternalPromptRequest, ExternalSelectRequest, ExternalSession, ExternalSessionCreateRequest,
    ExternalSessionUpdateRequest, validate_chat_attachments,
};

use crate::{
    api_error::ApiError,
    external_agents::{Live, PermissionError},
    state::AppState,
};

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
    let id = state.external.prompt(&id, request).ok_or_else(not_found)?;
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

impl From<PermissionError> for ApiError {
    fn from(error: PermissionError) -> Self {
        let (status, code, message) = match error {
            PermissionError::NotPending => (
                StatusCode::NOT_FOUND,
                ErrorCode::ApprovalNotPending,
                "The permission request is no longer pending",
            ),
            PermissionError::UnknownOption => (
                StatusCode::BAD_REQUEST,
                ErrorCode::InvalidRequest,
                "The permission request does not offer this option",
            ),
            PermissionError::Changed => (StatusCode::CONFLICT, ErrorCode::ApprovalChanged, "The request changed"),
            PermissionError::TooLong => (
                StatusCode::CONFLICT,
                ErrorCode::ApprovalTooLong,
                "The operation is too long to review and can only be declined",
            ),
        };
        Self::new(status, code, message)
    }
}

/// The session's agent process, without starting one: a stopped session has no
/// pending request.
fn waiting(state: &AppState, id: &str) -> Result<std::sync::Arc<Live>, ApiError> {
    state.external.running(id).ok_or_else(|| PermissionError::NotPending.into())
}

/// The whole operation, for the desktop UI. The phone's routes do not forward it.
pub async fn permission_details(
    State(state): State<AppState>,
    Path((id, request_id)): Path<(String, String)>,
) -> Result<Json<ExternalPermissionDetails>, ApiError> {
    Ok(Json(waiting(&state, &id)?.permission_details(&request_id)?))
}

pub async fn permission(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Result<Json<ExternalPermissionDecision>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let Json(request) = request.map_err(|_| bad_request("Invalid permission decision"))?;
    waiting(&state, &id)?.decide_permission(request)?;
    Ok(StatusCode::NO_CONTENT)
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
