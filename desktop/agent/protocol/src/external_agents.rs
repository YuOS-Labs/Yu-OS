//! External coding agents (Copilot, Claude Code, Codex, ...) driven by the
//! bridge over the Agent Client Protocol. The provider owns each session's
//! history; the bridge keeps only the session's identity and placement.

use serde::{Deserialize, Serialize};

use crate::ChatAttachment;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalAgentInfo {
    pub id: String,
    pub name: String,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSession {
    pub id: String,
    pub agent: String,
    pub agent_name: String,
    pub title: String,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub created_ms: i64,
    pub updated_ms: i64,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub running: bool,
    /// The agent waits for the user to answer a permission request.
    #[serde(default)]
    pub waiting: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalSessionCreateRequest {
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalSessionUpdateRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalPromptRequest {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<ChatAttachment>,
    /// Tell the parent conversation how this prompt's turn ends.
    #[serde(default)]
    pub report: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalPermissionDecision {
    pub request_id: String,
    /// `None` declines the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalSelectRequest {
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalChoice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalPermissionOption {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalPlanEntry {
    pub content: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalPrompt {
    pub id: String,
    pub text: String,
}

/// One entry in a session's event log. A viewer first receives the retained
/// log and then live entries, and rebuilds the transcript from them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExternalEvent {
    Status {
        running: bool,
        ready: bool,
    },
    UserMessage {
        text: String,
        #[serde(default)]
        images: usize,
    },
    /// History replay of a user prompt, streamed in pieces.
    UserChunk {
        text: String,
    },
    MessageChunk {
        text: String,
    },
    ThoughtChunk {
        text: String,
    },
    ToolCall {
        id: String,
        title: String,
        #[serde(default)]
        kind: String,
        #[serde(default)]
        status: String,
        #[serde(default)]
        input: serde_json::Value,
    },
    ToolCallUpdate {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
    },
    Plan {
        entries: Vec<ExternalPlanEntry>,
    },
    PermissionRequest {
        request_id: String,
        title: String,
        options: Vec<ExternalPermissionOption>,
    },
    PermissionResolved {
        request_id: String,
    },
    Queue {
        prompts: Vec<ExternalPrompt>,
    },
    Models {
        available: Vec<ExternalChoice>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<String>,
    },
    Modes {
        available: Vec<ExternalChoice>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<String>,
    },
    Usage {
        used: u64,
        size: u64,
    },
    TurnEnded {
        stop_reason: String,
    },
    Error {
        message: String,
    },
    /// The log restarted (process restart or reload); discard earlier entries.
    Reset,
}
