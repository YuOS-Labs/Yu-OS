use std::path::PathBuf;

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
};

use crate::{api_error::ApiError, state::AppState};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopilotPromptRequest {
    pub prompt: String,
    pub session_id: Option<String>,
    pub cwd: String,
}

#[derive(Debug, Serialize)]
pub struct CopilotPromptResponse {
    pub session_id: String,
    pub text: String,
    pub permission_cancelled: bool,
}

pub async fn prompt(
    State(_state): State<AppState>,
    Json(request): Json<CopilotPromptRequest>,
) -> Result<Json<CopilotPromptResponse>, ApiError> {
    if request.prompt.trim().is_empty() || request.prompt.len() > 64 * 1024 {
        return Err(ApiError::new(
            axum::http::StatusCode::BAD_REQUEST,
            yuos_agent_protocol::ErrorCode::InvalidRequest,
            "Prompt must contain between 1 and 65536 bytes",
        ));
    }

    let cwd = PathBuf::from(&request.cwd)
        .canonicalize()
        .map_err(|error| {
            ApiError::new(
                axum::http::StatusCode::BAD_REQUEST,
                yuos_agent_protocol::ErrorCode::InvalidRequest,
                format!("Invalid working directory: {error}"),
            )
        })?;
    if !cwd.is_dir() {
        return Err(ApiError::new(
            axum::http::StatusCode::BAD_REQUEST,
            yuos_agent_protocol::ErrorCode::InvalidRequest,
            "Working directory is not a directory",
        ));
    }

    let mut process = AcpProcess::start(&cwd).await?;
    process.initialize().await?;
    let session_id = match request.session_id {
        Some(session_id) => {
            process.load_session(&cwd, &session_id).await?;
            session_id
        }
        None => process.new_session(&cwd).await?,
    };
    let (text, permission_cancelled) = process.prompt(&session_id, &request.prompt).await?;
    process.stop().await;

    Ok(Json(CopilotPromptResponse {
        session_id,
        text,
        permission_cancelled,
    }))
}

struct AcpProcess {
    child: Child,
    input: ChildStdin,
    output: BufReader<tokio::process::ChildStdout>,
    next_id: u64,
    permission_cancelled: bool,
}

impl AcpProcess {
    async fn start(cwd: &std::path::Path) -> Result<Self, ApiError> {
        let mut child = Command::new("copilot")
            .arg("--acp")
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                ApiError::service_unavailable(format!("Unable to start Copilot ACP: {error}"))
            })?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| ApiError::bad_gateway("Copilot ACP stdin is unavailable"))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| ApiError::bad_gateway("Copilot ACP stdout is unavailable"))?;
        Ok(Self {
            child,
            input,
            output: BufReader::new(output),
            next_id: 1,
            permission_cancelled: false,
        })
    }

    async fn initialize(&mut self) -> Result<(), ApiError> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientInfo": {"name": "yuos-agent", "version": env!("CARGO_PKG_VERSION")},
                "clientCapabilities": {}
            }),
        )
        .await?;
        self.notify("initialized", json!({})).await
    }

    async fn new_session(&mut self, cwd: &std::path::Path) -> Result<String, ApiError> {
        let result = self
            .request(
                "session/new",
                json!({"cwd": cwd.to_string_lossy(), "mcpServers": []}),
            )
            .await?;
        result
            .get("sessionId")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| ApiError::bad_gateway("Copilot ACP omitted the session ID"))
    }

    async fn load_session(
        &mut self,
        cwd: &std::path::Path,
        session_id: &str,
    ) -> Result<(), ApiError> {
        self.request(
            "session/load",
            json!({
                "cwd": cwd.to_string_lossy(),
                "mcpServers": [],
                "sessionId": session_id
            }),
        )
        .await
        .map(|_| ())
    }

    async fn prompt(&mut self, session_id: &str, prompt: &str) -> Result<(String, bool), ApiError> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": prompt}]
            }
        }))
        .await?;

        let mut text = String::new();
        loop {
            let message = self.read_message().await?;
            if self.handle_server_request(&message).await? {
                continue;
            }
            if message.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(error) = message.get("error") {
                    return Err(ApiError::bad_gateway(format!(
                        "Copilot ACP prompt failed: {}",
                        error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown error")
                    )));
                }
                return Ok((text, self.permission_cancelled));
            }

            match message.get("method").and_then(Value::as_str) {
                Some("session/update") => {
                    if let Some(chunk) = message
                        .pointer("/params/update")
                        .and_then(extract_agent_text)
                    {
                        text.push_str(&chunk);
                    }
                }
                _ => {}
            }
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, ApiError> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }))
        .await?;

        loop {
            let message = self.read_message().await?;
            if self.handle_server_request(&message).await? {
                continue;
            }
            if message.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(error) = message.get("error") {
                return Err(ApiError::bad_gateway(format!(
                    "Copilot ACP {method} failed: {}",
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error")
                )));
            }
            return Ok(message.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), ApiError> {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }

    async fn handle_server_request(&mut self, message: &Value) -> Result<bool, ApiError> {
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Ok(false);
        };
        let Some(request_id) = message.get("id") else {
            return Ok(false);
        };
        if method == "session/request_permission" {
            self.permission_cancelled = true;
            self.write(&json!({
                "jsonrpc": "2.0",
                "id": request_id,
                "result": {"outcome": "cancelled"}
            }))
            .await?;
        } else {
            self.write(&json!({
                "jsonrpc": "2.0",
                "id": request_id,
                "error": {
                    "code": -32601,
                    "message": "Client method is not supported by the Yu Agent bridge"
                }
            }))
            .await?;
        }
        Ok(true)
    }

    async fn write(&mut self, message: &Value) -> Result<(), ApiError> {
        let mut line = serde_json::to_vec(message)
            .map_err(|error| ApiError::bad_gateway(error.to_string()))?;
        line.push(b'\n');
        self.input.write_all(&line).await.map_err(|error| {
            ApiError::bad_gateway(format!("Writing to Copilot ACP failed: {error}"))
        })
    }

    async fn read_message(&mut self) -> Result<Value, ApiError> {
        let mut line = String::new();
        let bytes = self.output.read_line(&mut line).await.map_err(|error| {
            ApiError::bad_gateway(format!("Reading from Copilot ACP failed: {error}"))
        })?;
        if bytes == 0 {
            return Err(ApiError::bad_gateway("Copilot ACP closed its output"));
        }
        serde_json::from_str(&line)
            .map_err(|error| ApiError::bad_gateway(format!("Invalid Copilot ACP message: {error}")))
    }

    async fn stop(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

fn extract_agent_text(update: &Value) -> Option<String> {
    if update.get("sessionUpdate")?.as_str()? != "agent_message_chunk" {
        return None;
    }
    let content = update.get("content")?;
    (content.get("type")?.as_str()? == "text")
        .then(|| content.get("text")?.as_str().map(ToOwned::to_owned))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::extract_agent_text;
    use serde_json::json;

    #[test]
    fn extracts_only_agent_text_chunks() {
        assert_eq!(
            extract_agent_text(&json!({
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "hello"}
            })),
            Some("hello".to_string())
        );
        assert_eq!(
            extract_agent_text(&json!({
                "sessionUpdate": "agent_thought_chunk",
                "content": {"type": "text", "text": "private"}
            })),
            None
        );
    }
}
