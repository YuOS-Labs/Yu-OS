use super::*;
use crate::agent::llm::{registry, ContentBlock, Message, Role, Tool, ToolChoice};
use crate::config::AgentConfig;

fn request() -> ChatRequest {
    ChatRequest {
        model: "test".into(),
        system: Some("system".into()),
        messages: vec![Message::user_text("hello")],
        tools: vec![],
        tool_choice: ToolChoice::Auto,
        max_tokens: Some(16),
        temperature: Some(0.5),
        top_p: Some(0.9),
        stop_sequences: vec![],
        extra: json!({"store":true,"metadata":"ignore"}),
    }
}

#[test]
fn plan_request_preserves_context_and_tools() {
    let mut r = request();
    r.tools.push(Tool {
        name: "example".into(),
        description: "example".into(),
        input_schema: json!({"type":"object"}),
    });
    r.messages.push(Message {
        role: Role::Assistant,
        content: vec![
            ContentBlock::Reasoning {
                id: "rs".into(),
                summary: vec![],
                encrypted_content: Some("opaque".into()),
            },
            ContentBlock::ToolUse {
                id: "c".into(),
                name: "example".into(),
                input: json!({}),
            },
        ],
    });
    r.messages.push(Message {
        role: Role::Tool,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "c".into(),
            content: "ok".into(),
            is_error: false,
        }],
    });
    let v = body(r, "test").unwrap();
    assert_eq!(v["stream"], true);
    assert_eq!(v["store"], false);
    assert_eq!(v["input"][0]["role"], "developer");
    assert_eq!(v["input"][2]["encrypted_content"], "opaque");
    assert_eq!(v["input"][3]["namespace"], "yuos");
    assert_eq!(v["input"][4]["call_id"], "c");
    assert_eq!(v["tools"][0]["tools"][0]["name"], "example");
    for key in ["max_output_tokens", "temperature", "top_p", "metadata"] {
        assert!(v.get(key).is_none());
    }
}

#[test]
fn refuses_capped_turns_and_alternate_credential_sources() {
    let mut r = request();
    r.extra["__yuos_reserved_output"] = json!(true);
    assert!(matches!(body(r, "test"), Err(LlmError::InvalidRequest(_))));
    let mut cfg = AgentConfig {
        api_key_credential: Some(CREDENTIAL.into()),
        base_url: Some("https://example.org".into()),
        ..Default::default()
    };
    assert!(registry::build("chatgpt", "test", &cfg).is_err());
    cfg.base_url = None;
    cfg.api_key_envs.push("TEST".into());
    assert!(registry::build("chatgpt", "test", &cfg).is_err());
}

#[tokio::test]
async fn buffered_probe_consumes_terminal_usage() {
    let events = [
        json!({"type":"response.output_text.delta","item_id":"i","output_index":0,"content_index":0,"delta":"OK"}),
        json!({"type":"response.completed","response":{"status":"completed","model":"test","output":[],"usage":{"input_tokens":3,"output_tokens":2}}}),
    ];
    let bytes = futures_util::stream::iter(
        events.map(|e| Ok(bytes::Bytes::from(format!("data: {e}\n\n")))),
    );
    let stream = openai_responses::ResponsesStream::new(bytes, "test".into(), None, None);
    let response = accumulate::accumulate_stream(stream.boxed(), accumulate::null_sink(), "test")
        .await
        .unwrap();
    assert_eq!(response.usage.output_tokens, 2);
    assert!(matches!(&response.content[0],ContentBlock::Text{text} if text=="OK"));
}
