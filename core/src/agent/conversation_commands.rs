use super::llm;
#[cfg(test)]
use super::{memory,runtime};
use serde_json::{json, Value};

pub(super) fn ask_cmd(args: &[String]) -> Result<Value, String> {
    let mut full = false;
    let mut session_id: Option<String> = None;
    let mut workspace_id: Option<String> = None;
    let mut timeout_ms: Option<u64> = None;
    let mut positional: Vec<String> = Vec::with_capacity(args.len());
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--full" => {
                full = true;
                i += 1;
            }
            "--no-full" => {
                full = false;
                i += 1;
            }
            "--session" => {
                let value = args
                    .get(i + 1)
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| "--session needs a non-empty id".to_string())?;
                session_id = Some(value.clone());
                i += 2;
            }
            "--space" | "--workspace-id" => {
                let id=args.get(i+1).ok_or("--space requires a Workspace UUID")?;
                crate::workspaces::validate_id(id)?;
                workspace_id=Some(id.clone());
                i+=2;
            }
            "--timeout-secs" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "--timeout-secs needs a positive integer".to_string())?;
                let seconds = value
                    .parse::<u64>()
                    .map_err(|_| "--timeout-secs needs a positive integer".to_string())?;
                if seconds == 0 {
                    return Err("--timeout-secs needs a positive integer".to_string());
                }
                timeout_ms = Some(
                    seconds
                        .checked_mul(1_000)
                        .ok_or_else(|| "--timeout-secs is too large".to_string())?,
                );
                i += 2;
            }
            other if other.starts_with("--") => {
                return Err(format!(
                    "unknown ask flag: {other}. supported: --full | --no-full | --session <id> | --timeout-secs <n>"
                ));
            }
            _ => {
                positional.push(args[i].clone());
                i += 1;
            }
        }
    }
    let prompt = positional.first().cloned().unwrap_or_default();
    if prompt.is_empty() {
        return Err(
            "usage: yu agent ask \"<prompt>\" [--full] [--session <id>] [--timeout-secs <n>]"
                .into(),
        );
    }
    let envelope = crate::yuosd::agent_client::ask_in_space(
        &prompt,session_id.as_deref(),workspace_id.as_deref(),timeout_ms.unwrap_or(24*60*60*1000),
    )?;
    if full {
        Ok(envelope)
    } else {
        match envelope.get("answer").and_then(|value| value.as_str()) {
            Some(answer) => {
                println!("{answer}");
                Ok(Value::Null)
            }
            None => Ok(envelope),
        }
    }
}

/// Recover from a poisoned [`std::sync::Mutex`] by taking the inner
/// data. Poisoning means a previous holder panicked, but for the
/// `LiveSink` / `ChatSink` aggregators that's strictly informational
/// — none of the data they hold becomes corrupted by a panic in
/// another tool-call thread, so silently dropping the poison flag
/// keeps the rest of the run going instead of aborting it. Callers
/// that need to surface partial state to JSON / stderr would
/// otherwise inherit a cascade of `.unwrap()` panics.
#[inline]
fn mlock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn should_render_evidence_warning(
    stdout_is_tty: bool,
    status: &crate::agent::runtime::evidence::EvidenceStatus,
) -> bool {
    !stdout_is_tty
        && !matches!(
            status,
            crate::agent::runtime::evidence::EvidenceStatus::Verified
                | crate::agent::runtime::evidence::EvidenceStatus::NotRequired
        )
}

fn format_tool_failure(name: &str, latency_ms: u64, content_preview: &str) -> String {
    let elapsed =
        crate::agent::display::format_duration(std::time::Duration::from_millis(latency_ms));
    let header = format!("[tool failed: {name} after {elapsed}]");
    let detail = content_preview.trim();
    if detail.is_empty() {
        header
    } else {
        format!("{header}\n{detail}")
    }
}

#[derive(Debug, Default)]
struct TerminalOutputState {
    line_open: bool,
}

impl TerminalOutputState {
    fn reset(&mut self) {
        self.line_open = false;
    }

    fn write_text(&mut self, out: &mut impl std::io::Write, text: &str) {
        if text.is_empty() {
            return;
        }
        let _ = out.write_all(text.as_bytes());
        self.line_open = !text.ends_with('\n');
    }

    fn write_line(&mut self, out: &mut impl std::io::Write, line: &str) {
        if self.line_open {
            let _ = writeln!(out);
        }
        let _ = writeln!(out, "{line}");
        self.line_open = false;
    }

    fn finish_line(&mut self, out: &mut impl std::io::Write) {
        if self.line_open {
            let _ = writeln!(out);
            self.line_open = false;
        }
    }
}

/// `yu agent providers [--names <a,b,c>] [--probe-credentials]`
/// — diagnostic snapshot of every linked LLM provider plus the
/// canonical credential surface that would configure each one.
///
/// For the *active* provider (`config.agent.provider`) the user's
/// real `AgentConfig` is used so `is_configured` reflects what the
/// runtime actually sees. For the others a synthetic config is
/// substituted that hard-codes the canonical env-var + credential
/// names per alias (the convention this binary documents); that
/// way the answer to "what would happen if I switched my config
/// to provider X right now?" is honest, not a misleading
/// `not_configured` from a default-empty config.
///
/// `--probe-credentials` additionally scans the credential store
/// directly via `crate::credential::try_load(name, "agent")`. This
/// is opt-in because the probe touches `<data_dir>/credentials/`
/// which can be slow on networked storage; the env-var probe is
/// always cheap and always on.
/// Internal: single-turn streaming helper. The async core that the
/// removed `yu agent stream` CLI used to call. Kept as a helper
/// so the streaming unit tests still exercise text accumulation,
/// tool-call surfacing, warnings, etc. on the no-tools / no-memory
/// path. Not reachable from any CLI today — `yu agent ask
/// --stream` uses `live_cmd_async` (the full agent loop) instead.
async fn stream_cmd_async(
    provider: std::sync::Arc<dyn llm::Provider>,
    cfg: &crate::config::AgentConfig,
    user_prompt: &str,
) -> Result<Value, String> {
    use crate::agent::llm::types::{
        ChatRequest, FinishReason, Message, StreamEvent, ToolChoice, Usage,
    };
    use futures_util::StreamExt;
    use std::io::Write;

    let extra = cfg.system_prompt_path.as_deref().map(std::path::Path::new);
    let system = crate::agent::prompt::build_system_prompt_for(extra, Some(user_prompt));

    let request = ChatRequest {
        model: cfg.model.clone(),
        messages: vec![Message::user_text(user_prompt)],
        system: Some(system),
        tools: Vec::new(),
        tool_choice: ToolChoice::Auto,
        max_tokens: Some(cfg.max_tokens),
        temperature: Some(cfg.temperature),
        top_p: None,
        stop_sequences: Vec::new(),
        extra: serde_json::Value::Null,
    };

    let mut stream = provider
        .chat_stream(request)
        .await
        .map_err(|e| format!("chat_stream: {e}"))?;

    let mut answer = String::new();
    let mut finish: Option<FinishReason> = None;
    let mut usage = Usage::default();
    let mut tool_calls: Vec<serde_json::Value> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    let stderr = std::io::stderr();
    let mut err_lock = stderr.lock();

    while let Some(event) = stream.next().await {
        match event {
            Ok(StreamEvent::TextDelta { text }) => {
                answer.push_str(&text);
                let _ = err_lock.write_all(text.as_bytes());
                let _ = err_lock.flush();
            }
            Ok(StreamEvent::ToolUseStart { id, name }) => {
                let _ = writeln!(err_lock, "\n[tool_use_start id={id} name={name}]");
            }
            Ok(StreamEvent::ToolInputDelta { partial_json, .. }) => {
                let _ = err_lock.write_all(partial_json.as_bytes());
                let _ = err_lock.flush();
            }
            Ok(StreamEvent::ToolUse(call)) => {
                let _ = writeln!(
                    err_lock,
                    "\n[tool_use id={} name={}] {}",
                    call.id, call.name, call.input
                );
                tool_calls.push(serde_json::json!({
                    "id": call.id,
                    "name": call.name,
                    "input": call.input,
                }));
            }
            Ok(StreamEvent::Reasoning { .. }) => {}
            Ok(StreamEvent::ToolState { .. }) => {}
            Ok(StreamEvent::Message(resp)) => {
                // Non-streaming providers (mock / openai_compat /
                // gemini / bedrock / llama_local today) emit the
                // whole response as a single Message event. Render
                // its assembled text and tool_calls so the UX
                // still looks like a stream.
                for block in &resp.content {
                    if let crate::agent::llm::types::ContentBlock::Text { text } = block {
                        answer.push_str(text);
                        let _ = err_lock.write_all(text.as_bytes());
                    }
                }
                for call in &resp.tool_calls {
                    let _ = writeln!(
                        err_lock,
                        "\n[tool_use id={} name={}] {}",
                        call.id, call.name, call.input
                    );
                    tool_calls.push(serde_json::json!({
                        "id": call.id,
                        "name": call.name,
                        "input": call.input,
                    }));
                }
                let _ = err_lock.flush();
            }
            Ok(StreamEvent::Done {
                finish: f,
                usage: u,
            }) => {
                finish = Some(f);
                usage = u;
                let _ = writeln!(err_lock);
                let _ = err_lock.flush();
            }
            Ok(StreamEvent::Warning { message }) => {
                let _ = writeln!(err_lock, "\n[warning] {message}");
                warnings.push(message);
            }
            Err(e) => {
                let _ = writeln!(err_lock, "\n[error] {e}");
                return Err(format!("stream error: {e}"));
            }
        }
    }

    Ok(json!({
        "answer": answer,
        "finish": finish.map(|f| format!("{f:?}")),
        "tool_calls": tool_calls,
        "usage": {
            "input_tokens": usage.input_tokens,
            "output_tokens": usage.output_tokens,
            "cache_read_tokens": usage.cache_read_tokens,
            "cache_write_tokens": usage.cache_write_tokens,
        },
        "warnings": warnings,
        "provider": provider.name(),
        "model": cfg.model,
    }))
}

/// Select the Yu OS-owned full-screen terminal or the compatible line interface.
/// App-gated requests remain exclusively under `yu ai chat --app`.
pub(super) fn chat_cmd(args: &[String]) -> Result<Value, String> {
    let options = super::terminal::ChatOptions::parse(args)?;
    if options.use_tui(
        super::terminal::interactive_terminal(),
        super::terminal::dumb_terminal(),
    )? {
        return super::terminal::run(options);
    }
    chat_plain_cmd(options)
}

/// Preserve the existing session-aware REPL and its stdout/stderr contract.
fn chat_plain_cmd(options: super::terminal::ChatOptions) -> Result<Value, String> {
    super::terminal::run_plain(options)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/conversation_commands.rs"
    ));
}
