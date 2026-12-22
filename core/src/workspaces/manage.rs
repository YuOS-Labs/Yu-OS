//! What may be managed without the owner's own surface.
//!
//! One definition shared by capability-holding Apps and the Agent's private
//! exchange. Deletion, notes, Activity membership and temporary cross-Workspace
//! reads stay owner-only. The projected view carries no note bodies; Root adds
//! them only for the owner's Agent working outside any Workspace.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{validate_id, Workspace, WorkspaceAction, WorkspaceList, WorkspaceView};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ManageRequest {
    List {},
    Get { id: String },
    Change { change: WorkspaceAction },
}

impl ManageRequest {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::List {} => Ok(()),
            Self::Get { id } => validate_id(id),
            Self::Change { change } => change.validate(),
        }
    }

    /// A change this surface refuses whatever the caller holds.
    pub fn owner_only(&self) -> bool {
        match self {
            Self::Change { change } => !matches!(
                change,
                WorkspaceAction::Create { .. }
                    | WorkspaceAction::Update { .. }
                    | WorkspaceAction::Archive { .. }
                    | WorkspaceAction::Tag { .. }
                    | WorkspaceAction::Untag { .. }
                    | WorkspaceAction::AttachObject { .. }
                    | WorkspaceAction::DetachObject { .. }
            ),
            _ => false,
        }
    }
}

fn summary(workspace: &Workspace) -> Value {
    json!({
        "id": workspace.id,
        "name": workspace.name,
        "description": workspace.description,
        "state": workspace.state,
        "revision": workspace.revision,
        "updated_at": workspace.updated_at,
    })
}

pub fn project_list(list: &WorkspaceList) -> Value {
    json!({"workspaces": list.workspaces.iter().map(summary).collect::<Vec<_>>()})
}

/// The Agent's view of one Workspace: definition and shared sources, note
/// titles only, and no temporary read selections.
pub fn project_view(view: &WorkspaceView) -> Value {
    let mut workspace = summary(&view.workspace);
    workspace["context"] = json!(view.workspace.context);
    json!({
        "workspace": workspace,
        "shared": view.tags.iter().map(|tag| json!({
            "share_id": tag.id,
            "path": tag.path,
            "kind": tag.kind,
        })).collect::<Vec<_>>(),
        "objects": view.objects.iter().map(|member| json!({
            "member_id": member.id,
            "app_id": member.object.app_id,
            "object_type": member.object.object_type,
            "object_id": member.object.object_id,
            "revision": member.object.revision,
        })).collect::<Vec<_>>(),
        "notes": view.notes.iter().map(|note| json!({
            "id": note.id,
            "title": note.title,
            "source": note.source,
        })).collect::<Vec<_>>(),
        "activities": view.activity_ids.len(),
    })
}
