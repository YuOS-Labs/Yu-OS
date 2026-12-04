use crate::{api_error::ApiError, state::AppState};
use axum::{
    Json,
    extract::{Path, State},
};
use serde_json::Value;
use yuosd_client::Command;

/// Owner-scoped OS views the native Agent shares with the Web UI. Each name
/// maps to an existing `yuosd` route; the broker still decides authority.
const ALLOWED: &[Command] = &[
    Command::AppStoreInstalled,
    Command::PermissionPending,
    Command::PermissionRecent,
    Command::PermissionDecide,
    Command::NotificationList,
    Command::NotificationRead,
    Command::NotificationReadAll,
    Command::NotificationAcknowledge,
    Command::NotificationDismiss,
    Command::ContextEventQuery,
    Command::SchedulerRun,
];

pub async fn call(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let command = ALLOWED
        .iter()
        .copied()
        .find(|command| command.as_str() == name)
        .ok_or_else(|| ApiError::new(axum::http::StatusCode::NOT_FOUND, yuos_agent_protocol::ErrorCode::InvalidRequest, format!("Unsupported OS view: {name}")))?;
    state
        .yuosd
        .call(command, body)
        .await
        .map(Json)
        .map_err(|error| ApiError::bad_gateway(error.to_string()))
}
