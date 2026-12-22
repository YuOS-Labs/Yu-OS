//! Owner-delegated Workspace management for the system Agent.
//!
//! Root derives the owner from the task's lease and applies the owner's own
//! management implementation; there is no owner or database selector.

use super::exposure::{MemoryExposure, ToolExposure};
use super::{Tool, ToolResult};
use crate::agent::trust::{SourceKind, TrustClass};
use crate::workspaces::gateway::{self, ContextOperation};
use crate::workspaces::{ManageRequest, WorkspaceAction, WorkspaceDraft};
use async_trait::async_trait;
use serde_json::{json, Value};

pub(crate) struct WorkspaceManageTool;

/// One exchange, or an update that must first read the current definition.
#[derive(Debug, PartialEq)]
enum Plan {
    Request(ManageRequest),
    Update {
        id: String,
        revision: u64,
        name: Option<String>,
        description: Option<String>,
        context: Option<String>,
    },
}

fn text(input: &Value, field: &str) -> Result<Option<String>, String> {
    match input.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("{field} must be a string")),
    }
}

fn required(input: &Value, field: &str) -> Result<String, String> {
    text(input, field)?.ok_or_else(|| format!("{field} is required for this command"))
}

fn revision(input: &Value) -> Result<u64, String> {
    input
        .get("expected_revision")
        .and_then(Value::as_u64)
        .ok_or_else(|| "expected_revision from `show` is required for this command".to_string())
}

fn parse(input: &Value) -> Result<Plan, String> {
    let command = required(input, "command")?;
    let change = |change| Plan::Request(ManageRequest::Change { change });
    Ok(match command.as_str() {
        "list" => Plan::Request(ManageRequest::List {}),
        "show" => Plan::Request(ManageRequest::Get {
            id: required(input, "id")?,
        }),
        "create" => change(WorkspaceAction::Create {
            draft: WorkspaceDraft {
                name: required(input, "name")?,
                description: text(input, "description")?.unwrap_or_default(),
                context: text(input, "context")?.unwrap_or_default(),
            },
        }),
        "update" => {
            let name = text(input, "name")?;
            let description = text(input, "description")?;
            let context = text(input, "context")?;
            if name.is_none() && description.is_none() && context.is_none() {
                return Err("update needs at least one of name, description or context".into());
            }
            Plan::Update {
                id: required(input, "id")?,
                revision: revision(input)?,
                name,
                description,
                context,
            }
        }
        "archive" | "restore" => change(WorkspaceAction::Archive {
            id: required(input, "id")?,
            expected_revision: revision(input)?,
            archived: command == "archive",
        }),
        "share" => change(WorkspaceAction::Tag {
            id: required(input, "id")?,
            expected_revision: revision(input)?,
            path: required(input, "path")?,
            kind: None,
        }),
        "unshare" => change(WorkspaceAction::Untag {
            id: required(input, "id")?,
            expected_revision: revision(input)?,
            tag_id: required(input, "share_id")?,
        }),
        "share_object" => change(WorkspaceAction::AttachObject {
            id: required(input, "id")?,
            expected_revision: revision(input)?,
            object: crate::workspaces::WorkspaceObjectRef {
                app_id: required(input, "app_id")?,
                object_type: required(input, "object_type")?,
                object_id: required(input, "object_id")?,
                revision: text(input, "object_revision")?,
            },
        }),
        "unshare_object" => change(WorkspaceAction::DetachObject {
            id: required(input, "id")?,
            expected_revision: revision(input)?,
            member_id: required(input, "member_id")?,
        }),
        other => return Err(format!("unknown command `{other}`")),
    })
}

/// Apply only the supplied fields to the definition the owner currently has.
fn merged(
    current: &Value,
    revision: u64,
    name: Option<String>,
    description: Option<String>,
    context: Option<String>,
) -> Result<WorkspaceDraft, String> {
    let workspace = &current["workspace"];
    if workspace["revision"].as_u64() != Some(revision) {
        return Err("the Workspace changed since it was shown; show it again".into());
    }
    let field = |key: &str| workspace[key].as_str().unwrap_or_default().to_string();
    Ok(WorkspaceDraft {
        name: name.unwrap_or_else(|| field("name")),
        description: description.unwrap_or_else(|| field("description")),
        context: context.unwrap_or_else(|| field("context")),
    })
}

async fn exchange(request: ManageRequest) -> Result<Value, String> {
    gateway::request(ContextOperation::Manage { request }).await
}

#[async_trait]
impl Tool for WorkspaceManageTool {
    fn name(&self) -> &str {
        "yu_workspace_manage"
    }
    fn description(&self) -> &str {
        "Manage the owner's Workspaces: list them, show one, create, update its name/description/background, \
         archive or restore, share or unshare files and folders, and share or unshare App objects (for example \
         email messages or calendar events). Every change needs the expected_revision from `show`, and a stale \
         one is refused. Archived Workspaces stay readable. Outside a Workspace, `show` includes note contents; \
         inside one, titles only: use yu_workspace for the current Workspace's notes. What was learned in a \
         Workspace's conversations is in yu_memory note WORKSPACE-<id>.md. Deleting a \
         Workspace, editing owner notes, Activity membership and cross-Workspace reads are owner-only. Unattended \
         or delegated work cannot change Workspaces."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","properties":{
            "command":{"type":"string","enum":["list","show","create","update","archive","restore","share","unshare","share_object","unshare_object"]},
            "id":{"type":"string","description":"Workspace UUID from `list`"},
            "expected_revision":{"type":"integer","minimum":1},
            "name":{"type":"string","maxLength":240},
            "description":{"type":"string"},
            "context":{"type":"string","description":"Shared background every conversation in the Workspace receives"},
            "path":{"type":"string","description":"Absolute file or folder path to share read-only"},
            "share_id":{"type":"string","description":"share_id from `show`"},
            "app_id":{"type":"string","description":"Owning App id (e.g. `email`, `calendar`)"},
            "object_type":{"type":"string","description":"Declared object type (e.g. `mail-message`, `local-event`)"},
            "object_id":{"type":"string","description":"Opaque object identifier"},
            "object_revision":{"type":"string","description":"Optional object revision"},
            "member_id":{"type":"string","description":"member_id from `show`"}
        },"required":["command"],"additionalProperties":false})
    }
    fn exposure(&self) -> ToolExposure {
        ToolExposure::always().requiring_memory(
            [crate::caps::Verb::MEMORY_READ],
            MemoryExposure::SystemAgent,
        )
    }
    async fn exec(&self, input: Value) -> ToolResult {
        if let Err(error) = super::require_memory(
            crate::caps::Verb::MEMORY_READ,
            super::MemoryScope::SystemAgent,
        ) {
            return ToolResult::err(error.to_string());
        }
        let result = match parse(&input) {
            Err(error) => Err(error),
            Ok(Plan::Request(request)) => exchange(request).await,
            Ok(Plan::Update {
                id,
                revision,
                name,
                description,
                context,
            }) => match exchange(ManageRequest::Get { id: id.clone() }).await {
                Err(error) => Err(error),
                Ok(current) => match merged(&current, revision, name, description, context) {
                    Err(error) => Err(error),
                    Ok(draft) => {
                        exchange(ManageRequest::Change {
                            change: WorkspaceAction::Update {
                                id,
                                expected_revision: revision,
                                draft,
                            },
                        })
                        .await
                    }
                },
            },
        };
        match result {
            Ok(value) => super::yu_proxy::memory::memory_result_with_class(
                SourceKind::WorkspaceContext,
                SourceKind::WorkspaceContext
                    .class()
                    .least(TrustClass::UserControlledContext),
                &value,
            ),
            Err(error) => ToolResult::err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/tools/workspace_manage.rs"
    ));
}
