//! Chats with external coding agents, forwarded to the owner's desktop Agent
//! bridge. Allowing an agent's permission request is not offered here: it takes
//! a phone signature judged by yuosd (`phone_approvals::challenge_agent`).

use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, Method, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agent::web::state::AppState;
use crate::yuosd::external_agents::{endpoint, valid_session_id, PROTOCOL_VERSION};
use crate::yuosd::phone_approvals::ApprovalCode;

type ApiError = (StatusCode, Json<Value>);
type Reply = Result<Json<Value>, ApiError>;

fn failure(status: StatusCode, message: impl ToString) -> ApiError {
    (status, Json(json!({ "error": message.to_string() })))
}

async fn send(
    state: &AppState,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<reqwest::Response, ApiError> {
    let unavailable = |error: String| failure(StatusCode::SERVICE_UNAVAILABLE, error);
    let endpoint = endpoint(state.inner.owner_uid).map_err(unavailable)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .map_err(|error| unavailable(error.to_string()))?;
    let mut request = client
        .request(
            method,
            format!(
                "http://127.0.0.1:{}/api/external-agents{path}",
                endpoint.port
            ),
        )
        .bearer_auth(endpoint.token)
        .header("x-yuos-agent-protocol-version", PROTOCOL_VERSION);
    if let Some(body) = body {
        request = request.json(body);
    }
    let response = request
        .send()
        .await
        .map_err(|_| unavailable("the desktop Agent bridge is not reachable".into()))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let error: Value = response.json().await.unwrap_or_default();
    let (status, Json(mut body)) = failure(
        status,
        error["error"]
            .as_str()
            .unwrap_or("the desktop Agent bridge refused the request"),
    );
    if let Some(code) = ApprovalCode::of(&error) {
        body["code"] = json!(code.as_str());
    }
    Err((status, Json(body)))
}

async fn call(state: &AppState, method: Method, path: &str, body: Option<&Value>) -> Reply {
    let response = send(state, method, path, body).await?;
    if response.status() == StatusCode::NO_CONTENT {
        return Ok(Json(json!({ "ok": true })));
    }
    response
        .json()
        .await
        .map(Json)
        .map_err(|error| failure(StatusCode::BAD_GATEWAY, error))
}

fn session(id: &str, action: &str) -> Result<String, ApiError> {
    valid_session_id(id).map_err(|error| failure(StatusCode::NOT_FOUND, error))?;
    Ok(format!("/sessions/{id}{action}"))
}

pub async fn agents(State(state): State<AppState>) -> Reply {
    call(&state, Method::GET, "", None).await
}

pub async fn list(State(state): State<AppState>) -> Reply {
    call(&state, Method::GET, "/sessions", None).await
}

pub async fn create(State(state): State<AppState>, Json(body): Json<Value>) -> Reply {
    call(&state, Method::POST, "/sessions", Some(&body)).await
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Reply {
    call(&state, Method::PATCH, &session(&id, "")?, Some(&body)).await
}

pub async fn prompt(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Reply {
    call(&state, Method::POST, &session(&id, "/prompt")?, Some(&body)).await
}

pub async fn cancel(State(state): State<AppState>, Path(id): Path<String>) -> Reply {
    call(&state, Method::POST, &session(&id, "/cancel")?, None).await
}

#[derive(Deserialize)]
pub struct Decline {
    request_id: String,
}

pub async fn decline(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<Decline>,
) -> Reply {
    let Json(status) = call(&state, Method::GET, &session(&id, "/status")?, None).await?;
    let option = status["pending_permissions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|request| request["request_id"] == body.request_id.as_str())
        .filter_map(|request| request["options"].as_array())
        .flatten()
        .find(|option| option["kind"] == "reject_once")
        .map(|option| option["id"].clone());
    let decision = json!({ "request_id": body.request_id, "option_id": option });
    call(
        &state,
        Method::POST,
        &session(&id, "/permission")?,
        Some(&decision),
    )
    .await
}

/// The whole session log followed by live events, as the bridge sends them.
pub async fn events(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response<Body>, ApiError> {
    let response = send(&state, Method::GET, &session(&id, "/events")?, None).await?;
    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache, no-transform")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(response.bytes_stream()))
        .map_err(|error| failure(StatusCode::INTERNAL_SERVER_ERROR, error))
}
