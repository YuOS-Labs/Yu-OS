//! Anti-corruption translation from yuosd's generic JSON envelopes into the
//! stable desktop presentation protocol.

pub mod activities;
pub mod capability_policy;
pub mod continuity;
pub mod execution_limits;
pub mod monetary_budget;
pub mod scheduling_priority;

use std::sync::OnceLock;

use yuos_agent_protocol::{
    CancelResponse, DeltaPayload, DonePayload, HistoryMessage, HistoryResponse, ReasoningPayload,
    SessionSummary, StreamEvent, TaskStarted, ToolResultPayload, ToolStartPayload, ToolUsePayload,
    ToolUseStartPayload, TurnDonePayload, Usage, WarningPayload,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct CoreTaskStream {
    pub cursor: u64,
    #[serde(default)]
    pub events: Vec<CoreStreamRecord>,
    pub job: CoreJob,
    pub terminal: bool,
}

#[derive(Debug, Deserialize)]
pub struct CoreJob {
    pub id: String,
    pub status: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub response: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub turns_used: Option<u32>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub cancel_requested: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

impl CoreJob {
    pub fn into_done(self) -> Result<DonePayload, yuos_agent_protocol::StreamError> {
        match self.status.as_str() {
            "ok" => {}
            "error" | "cancelled" => {
                let message = if self.status == "cancelled" {
                    "agent task was cancelled".to_string()
                } else {
                    self.error
                        .unwrap_or_else(|| "agent task failed".to_string())
                };
                let mut error = yuos_agent_protocol::StreamError::new(message);
                error.task_status = Some(self.status);
                return Err(error);
            }
            status => {
                return Err(yuos_agent_protocol::StreamError::new(format!(
                    "unexpected terminal task state: {status}"
                )));
            }
        }
        let answer = self.response.clone();
        Ok(DonePayload {
            event_type: "done".to_string(),
            task_id: self.id,
            session_id: self.session_id,
            answer,
            response: self.response,
            turns_used: self.turns_used,
            provider: self.provider,
            model: self.model,
        })
    }

    pub fn into_cancel(self) -> CancelResponse {
        CancelResponse {
            id: self.id,
            status: self.status,
            cancelled: self.cancelled,
            cancel_requested: self.cancel_requested,
            reason: self.reason,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct CoreStreamRecord {
    #[serde(default)]
    event: Option<CoreAgentEvent>,
    #[serde(default)]
    progress: Option<CoreProgress>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum CoreAgentEvent {
    TextDelta {
        #[serde(default)]
        text: String,
    },
    ToolUseStart {
        #[serde(default)]
        id: String,
        #[serde(default)]
        name: String,
    },
    ToolInputDelta,
    ToolUse(CoreToolCall),
    Reasoning {
        #[serde(default)]
        summary: Vec<String>,
    },
    Message {
        #[serde(default)]
        content: Vec<CoreContentBlock>,
        #[serde(default)]
        tool_calls: Vec<CoreToolCall>,
    },
    Done {
        #[serde(default)]
        finish: Option<String>,
        #[serde(default)]
        usage: Usage,
    },
    Warning {
        #[serde(default)]
        message: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
struct CoreToolCall {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    input: Option<serde_json::Value>,
}

/// Tools whose input is itself the presentation: question cards and task lists.
const PRESENTED_INPUT_TOOLS: &[&str] = &["yu_clarify", "yu_todo"];

#[derive(Debug, Deserialize)]
struct CoreContentBlock {
    #[serde(rename = "type", alias = "kind")]
    kind: String,
    #[serde(default)]
    text: String,
}

#[derive(Debug, Deserialize)]
struct CoreProgress {
    kind: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    ok: Option<bool>,
    #[serde(default)]
    latency_ms: Option<u64>,
    #[serde(default)]
    bytes_returned: Option<u64>,
    #[serde(default)]
    error_preview: Option<String>,
    #[serde(default)]
    sources: Vec<yuos_agent_protocol::MemoryAccess>,
}

const MAX_ERROR_PREVIEW_BYTES: usize = 2 * 1024;

fn safe_error_preview(ok: Option<bool>, preview: Option<String>) -> Option<String> {
    if ok != Some(false) {
        return None;
    }
    let preview = preview.filter(|preview| !preview.is_empty())?;
    Some(bounded_redacted_text(preview))
}

fn bounded_redacted_text(preview: String) -> String {
    static REDACTORS: OnceLock<Vec<Regex>> = OnceLock::new();
    let mut redacted = preview;
    for pattern in REDACTORS.get_or_init(|| {
        [
            r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----",
            r"github_pat_[A-Za-z0-9_]{20,}",
            r"gh[opusr]_[A-Za-z0-9]{30,}",
            r"glpat-[A-Za-z0-9_\-]{10,}",
            r"xox[baprs]-[A-Za-z0-9\-]{10,}",
            r"AKIA[0-9A-Z]{16}",
            r"ASIA[0-9A-Z]{16}",
            r"AIza[0-9A-Za-z_\-]{35}",
            r"sk-[A-Za-z0-9_\-]{20,}",
            r"eyJ[A-Za-z0-9_\-]+\.[A-Za-z0-9_\-]+\.[A-Za-z0-9_\-]+",
            r"\b[MNO][A-Za-z0-9_\-]{23,}\.[A-Za-z0-9_\-]{6}\.[A-Za-z0-9_\-]{27,}\b",
            r"(?i)bearer\s+[A-Za-z0-9_\-\.=]{8,}",
            r"(?i)\b[a-z][a-z0-9+.\-]*://[^\s/@]+:[^\s/@]+@",
        ]
        .into_iter()
        .map(|pattern| Regex::new(pattern).expect("static redaction pattern"))
        .collect()
    }) {
        redacted = pattern.replace_all(&redacted, "[REDACTED]").into_owned();
    }
    truncate_utf8(&redacted, MAX_ERROR_PREVIEW_BYTES)
}

fn truncate_utf8(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let suffix = "...";
    let mut end = max_bytes.saturating_sub(suffix.len());
    while !value.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    format!("{}{suffix}", &value[..end])
}

#[derive(Debug, Deserialize)]
struct CoreSession {
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    last_ts_ms: Option<i64>,
    #[serde(default)]
    message_count: i64,
}

#[derive(Debug, Deserialize)]
struct CoreSessions {
    sessions: Vec<CoreSession>,
}

pub fn task_started(value: Value) -> Result<TaskStarted, String> {
    #[derive(Deserialize)]
    struct Submission {
        id: String,
        #[serde(default)]
        session_id: Option<String>,
    }

    let submission: Submission = serde_json::from_value(value)
        .map_err(|error| format!("invalid task.submit result: {error}"))?;
    if submission.id.is_empty() {
        return Err("yuosd task.submit returned an empty task id".to_string());
    }
    Ok(TaskStarted {
        task_id: submission.id,
        session_id: submission.session_id,
    })
}

pub fn task_stream(value: Value) -> Result<CoreTaskStream, String> {
    serde_json::from_value(value).map_err(|error| format!("invalid task.stream result: {error}"))
}

pub fn cancel_response(value: Value) -> Result<CancelResponse, String> {
    serde_json::from_value::<CoreJob>(value)
        .map(CoreJob::into_cancel)
        .map_err(|error| format!("invalid task.cancel result: {error}"))
}

pub fn sessions(value: Value) -> Result<Vec<SessionSummary>, String> {
    let sessions = serde_json::from_value::<CoreSessions>(value)
        .map(|response| response.sessions)
        .map_err(|error| format!("invalid memory.sessions result: {error}"))?;
    Ok(sessions
        .into_iter()
        .map(|session| {
            let compact = session
                .title
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let title = if compact.is_empty() {
                format!("Session {}", session.id.chars().take(8).collect::<String>())
            } else if compact.chars().count() > 80 {
                format!("{}...", compact.chars().take(80).collect::<String>())
            } else {
                compact
            };
            SessionSummary {
                id: session.id,
                presentation_id: None,
                title,
                created_at: None,
                updated_at: None,
                last_ts_ms: session.last_ts_ms,
                message_count: session.message_count,
                archived: false,
                manageable: false,
                legacy: false,
                running: false,
                parent_id: None,
                agent_path: None,
                workspace_id: None,
                activity_id: None,
            }
        })
        .collect())
}

pub fn history(value: Value) -> Result<HistoryResponse, String> {
    let mut response: HistoryResponse = serde_json::from_value(value)
        .map_err(|error| format!("invalid memory.history result: {error}"))?;
    response.messages.retain(|message| message.role != "system");
    sanitize_history_messages(&mut response.messages);
    response.n = response.messages.len();
    Ok(response)
}

pub fn sanitize_history_messages(messages: &mut [HistoryMessage]) {
    for message in messages {
        for result in &mut message.tool_results {
            let text = std::mem::take(&mut result.text);
            let candidate = result
                .error_preview
                .take()
                .filter(|preview| !preview.is_empty())
                .or_else(|| (!text.is_empty()).then_some(text));
            result.error_preview = safe_error_preview(Some(!result.is_error), candidate);
        }
    }
}

pub fn sanitize_task_presentations(jobs: &mut [yuos_agent_protocol::ConversationJob]) {
    for job in jobs {
        if let Some(presentation) = job.presentation.as_mut() {
            for tool in &mut presentation.tools {
                tool.error_preview = safe_error_preview(tool.ok, tool.error_preview.take());
            }
        }
    }
}

pub fn stream_events(
    record: CoreStreamRecord,
    turn_emitted_text: &mut bool,
    emitted_any_text: &mut bool,
) -> Vec<StreamEvent> {
    if let Some(progress) = record.progress {
        return progress_event(progress).into_iter().collect();
    }
    let Some(event) = record.event else {
        return Vec::new();
    };
    match event {
        CoreAgentEvent::TextDelta { text } if !text.is_empty() => {
            *turn_emitted_text = true;
            *emitted_any_text = true;
            vec![StreamEvent::Delta(DeltaPayload::new(text))]
        }
        CoreAgentEvent::ToolUseStart { id, name } => {
            vec![StreamEvent::ToolUseStart(ToolUseStartPayload { id, name })]
        }
        CoreAgentEvent::ToolInputDelta => Vec::new(),
        CoreAgentEvent::ToolUse(call) => vec![tool_use_event(call)],
        CoreAgentEvent::Reasoning { summary } => {
            let summary = summary
                .into_iter()
                .filter(|summary| !summary.trim().is_empty())
                .collect::<Vec<_>>();
            (!summary.is_empty())
                .then_some(StreamEvent::Reasoning(ReasoningPayload { summary }))
                .into_iter()
                .collect()
        }
        CoreAgentEvent::Message {
            content,
            tool_calls,
        } => {
            let mut events = Vec::new();
            if !*turn_emitted_text {
                let text = content
                    .into_iter()
                    .filter(|block| block.kind == "text")
                    .map(|block| block.text)
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.is_empty() {
                    *emitted_any_text = true;
                    events.push(StreamEvent::Delta(DeltaPayload::new(text)));
                }
            }
            events.extend(tool_calls.into_iter().map(tool_use_event));
            events
        }
        CoreAgentEvent::Done { finish, usage } => {
            *turn_emitted_text = false;
            vec![StreamEvent::TurnDone(TurnDonePayload { finish, usage })]
        }
        CoreAgentEvent::Warning { message } => {
            vec![StreamEvent::Warning(WarningPayload { message })]
        }
        CoreAgentEvent::TextDelta { .. } | CoreAgentEvent::Other => Vec::new(),
    }
}

fn tool_use_event(call: CoreToolCall) -> StreamEvent {
    let input = call
        .input
        .filter(|_| PRESENTED_INPUT_TOOLS.contains(&call.name.as_str()));
    StreamEvent::ToolUse(ToolUsePayload {
        id: call.id,
        name: call.name,
        input,
    })
}

fn progress_event(progress: CoreProgress) -> Option<StreamEvent> {
    match progress.kind.as_str() {
        "memory_sources" if progress.sources.len() <= 16 => Some(StreamEvent::MemorySources(
            yuos_agent_protocol::MemorySourcesPayload { id:progress.id, name:progress.name, sources:progress.sources },
        )),
        "tool_start" => Some(StreamEvent::ToolStart(ToolStartPayload {
            kind: Some(progress.kind),
            id: progress.id,
            name: progress.name,
            input: None,
        })),
        "tool_result" => Some(StreamEvent::ToolResult(ToolResultPayload {
            kind: Some(progress.kind),
            id: progress.id,
            name: progress.name,
            ok: progress.ok,
            preview: None,
            output: None,
            content: None,
            text: None,
            is_error: None,
            latency_ms: progress.latency_ms,
            bytes_returned: progress.bytes_returned,
            error_preview: safe_error_preview(progress.ok, progress.error_preview),
        })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/translation.rs"
    ));
}
