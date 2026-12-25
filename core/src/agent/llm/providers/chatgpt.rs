//! OpenAI Sign in with ChatGPT (OSS) plan inference. Only the OS setup
//! client sees registration details. This adapter cannot target a custom URL.
use super::{openai_chat, openai_responses};
use crate::agent::llm::{
    accumulate, construction::HttpTransport, ChatRequest, ChatResponse, LlmError, Provider, Result,
    StreamEvent,
};
use futures_util::stream::{BoxStream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

pub(crate) const CREDENTIAL: &str = "yuos_chatgpt_plan";
pub(crate) const API: &str = "https://api.openai.com/v1";

#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    pub host: String,
    pub client: String,
    pub subject: String,
    pub email: Option<String>,
    pub access: String,
    pub expires: u64,
    pub refresh: Option<String>,
}

impl Session {
    pub fn valid(&self) -> bool {
        !self.access.is_empty() && self.expires > jsonwebtoken::get_current_timestamp() + 30
    }
}

pub(crate) struct ChatGpt {
    pub configured: bool,
    // Resolve only the access token per call, so sign-out and renewal apply
    // even to an already constructed Agent.
    pub access: std::sync::Arc<dyn Fn() -> Result<String> + Send + Sync>,
    #[cfg(test)]
    pub test_endpoint: Option<String>,
    pub model: String,
    pub transport: HttpTransport,
    pub timeout: Duration,
}

fn body(mut req: ChatRequest, model: &str) -> Result<Value> {
    // The plan endpoint does not support a server-side output ceiling.
    if req.extra["__yuos_reserved_output"] == true {
        return Err(LlmError::InvalidRequest(
            "ChatGPT plan cannot enforce this Activity's output cap".into(),
        ));
    }
    let effort = req.extra.get("__yuos_reasoning_effort").cloned();
    req.extra = json!({"__yuos_reasoning_effort": effort});
    req.max_tokens = None;
    req.temperature = None;
    req.top_p = None;
    let mut body = openai_responses::build_request_body(&req, model, true);
    for item in body["input"]
        .as_array_mut()
        .expect("Responses input is an array")
    {
        if item["role"] == "system" {
            item["role"] = json!("developer");
        }
        if item["type"] == "function_call" {
            item["namespace"] = json!("yuos");
        }
    }
    if let Some(tools) = body.get_mut("tools") {
        *tools = json!([{"type":"namespace", "name":"yuos",
            "description":"Yu OS tools", "tools":tools.take()}]);
        if body["tool_choice"]["type"] == "function" {
            body["tool_choice"]["namespace"] = json!("yuos");
        }
    }
    Ok(body)
}

#[async_trait::async_trait]
impl Provider for ChatGpt {
    fn name(&self) -> &str {
        "chatgpt"
    }
    fn supported_models(&self) -> Vec<String> {
        vec![self.model.clone()]
    }
    fn is_configured(&self) -> bool {
        !self.model.is_empty() && self.configured
    }
    async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        accumulate::accumulate_stream(
            self.chat_stream(request).await?,
            accumulate::null_sink(),
            &self.model,
        )
        .await
    }
    async fn chat_stream(
        &self,
        request: ChatRequest,
    ) -> Result<BoxStream<'static, Result<StreamEvent>>> {
        let token = (self.access)()?;
        let url = format!("{API}/responses");
        #[cfg(test)]
        let url = self.test_endpoint.clone().unwrap_or(url);
        let response = self
            .transport
            .post(url, self.timeout)
            .bearer_auth(token)
            .header("Accept", "text/event-stream")
            .json(&body(request, &self.model)?)
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(openai_chat::classify_http_error(response.status(), b""));
        }
        Ok(openai_responses::ResponsesStream::new(
            response.bytes_stream(),
            self.model.clone(),
            None,
            None,
        )
        .boxed())
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/llm/providers/chatgpt.rs"
    ));
}
