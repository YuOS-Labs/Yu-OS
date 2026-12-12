//! OS Workspace integration for Yu OS Applications.
//!
//! Provides two capability tiers:
//! 1. [`offer`] — unprivileged hand-off for any desktop App (for example Files,
//!    Yu Mail, or Calendar) to pre-fill the owner's Workspace sharing confirmation
//!    sheet with paths and/or canonical [`ObjectRef`]s.
//! 2. Observation, reverse-lookup, and management calls (`list_workspaces`, `get`,
//!    `for_path`, `for_object`, `create`, `update`, `archive`, `share_path`,
//!    `unshare_path`, `share_object`, `unshare_object`) over `system.workspace.control`
//!    for official Apps holding `workspace.observe` / `workspace.manage`.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ask_yu::{self, LaunchError};
use crate::generated::ObjectRef;
use crate::objects;
use crate::BridgeError;

pub const MAX_OFFER_ITEMS: usize = 16;
const MAX_REQUEST_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceState {
    Active,
    Archived,
    Deleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    File,
    Directory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteSource {
    OwnerNote,
    AgentReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub description: String,
    pub context: String,
    pub state: WorkspaceState,
    pub revision: u64,
    #[serde(default)]
    pub access_revision: u64,
    #[serde(default)]
    pub cleanup_pending: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceTag {
    pub id: String,
    pub workspace_id: String,
    pub path: String,
    pub kind: ResourceKind,
    pub created_at: String,
}

impl ResourceTag {
    pub fn covers(&self, candidate: &Path) -> bool {
        let root = Path::new(&self.path);
        match self.kind {
            ResourceKind::File => candidate == root,
            ResourceKind::Directory => candidate.starts_with(root),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceObject {
    pub id: String,
    pub workspace_id: String,
    pub object: ObjectRef,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceNote {
    pub id: String,
    pub workspace_id: String,
    pub title: String,
    pub content: String,
    pub source: NoteSource,
    pub source_job_id: Option<String>,
    pub revision: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceView {
    pub schema: u32,
    pub workspace: Workspace,
    pub notes: Vec<WorkspaceNote>,
    pub tags: Vec<ResourceTag>,
    #[serde(default)]
    pub objects: Vec<WorkspaceObject>,
    pub activity_ids: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct WorkspacePatch<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub context: Option<&'a str>,
}

#[derive(Deserialize)]
struct WorkspaceListWire {
    workspaces: Vec<Workspace>,
}

fn validate_share_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.len() > 4096
        || !path.starts_with('/')
        || path == "/"
        || path.chars().any(char::is_control)
        || path.split('/').any(|part| part == "." || part == "..")
    {
        return Err("Workspace path must be a normalized absolute Linux path".into());
    }
    Ok(())
}

/// Build and validate the `workspace_share` offer payload without launching a process.
pub fn encode_offer(
    paths: &[String],
    objects: &[ObjectRef],
) -> Result<serde_json::Map<String, Value>, String> {
    let total = paths.len() + objects.len();
    if total == 0 || total > MAX_OFFER_ITEMS {
        return Err(format!(
            "Workspace offer requires 1..={MAX_OFFER_ITEMS} items (got {total})"
        ));
    }
    for path in paths {
        validate_share_path(path)?;
    }
    let mut object_uris = Vec::with_capacity(objects.len());
    for obj in objects {
        object_uris.push(Value::String(
            objects::format_reference(obj).map_err(|e| e.to_string())?,
        ));
    }
    let mut body = serde_json::Map::new();
    body.insert("intent".into(), Value::String("workspace_share".into()));
    if !paths.is_empty() {
        body.insert(
            "paths".into(),
            Value::Array(paths.iter().cloned().map(Value::String).collect()),
        );
    }
    if !object_uris.is_empty() {
        body.insert("objects".into(), Value::Array(object_uris));
    }
    Ok(body)
}

/// Ask the OS Agent UI to open the Workspace sharing confirmation sheet with
/// the given paths and/or App object references pre-filled. Requires no
/// `workspace.*` capability; the owner selects the target Workspace and confirms.
pub fn offer(
    app_id: &str,
    paths: &[String],
    objects: &[ObjectRef],
) -> Result<(), LaunchError> {
    let body = encode_offer(paths, objects).map_err(|msg| {
        LaunchError::Ready(std::io::Error::new(std::io::ErrorKind::InvalidInput, msg))
    })?;
    ask_yu::launch_named_context(app_id, body)
}

fn request<T: serde::de::DeserializeOwned>(payload: Value) -> Result<T, BridgeError> {
    let encoded = payload.to_string();
    if encoded.len() > MAX_REQUEST_BYTES {
        return Err(BridgeError::Decode {
            app: "__workspace".into(),
            verb: "request".into(),
            message: "Workspace request exceeds 256 KiB".into(),
        });
    }
    let bin_override = (std::env::var_os("YUOS_KERNEL_BIN").is_none()
        && Path::new("/usr/local/bin/yu").is_file())
    .then(|| std::ffi::OsStr::new("/usr/local/bin/yu"));
    let raw = crate::yu_call_json_structured_input(
        "__workspace",
        "--request-stdin",
        ["__workspace", "--request-stdin"],
        Some(encoded.as_bytes()),
        std::process::Stdio::piped(),
        bin_override,
    )
    .map_err(crate::StructuredCosError::into_bridge)?;
    serde_json::from_value(raw).map_err(|e| BridgeError::Decode {
        app: "__workspace".into(),
        verb: "decode".into(),
        message: e.to_string(),
    })
}

fn change(action: Value) -> Result<WorkspaceView, BridgeError> {
    request(json!({ "operation": "change", "change": action }))
}

/// List every non-deleted Workspace owned by the current user (`workspace.observe`).
pub fn list_workspaces() -> Result<Vec<Workspace>, BridgeError> {
    let list: WorkspaceListWire = request(json!({ "operation": "list" }))?;
    Ok(list.workspaces)
}

/// Read one Workspace with its shared paths, object members, and notes (`workspace.observe`).
pub fn get(id: &str) -> Result<WorkspaceView, BridgeError> {
    request(json!({ "operation": "get", "id": id }))
}

/// Return all active Workspaces whose shared paths cover `path` (`workspace.observe`).
pub fn for_path(path: &str) -> Result<Vec<Workspace>, BridgeError> {
    validate_share_path(path).map_err(|message| BridgeError::Decode {
        app: "__workspace".into(),
        verb: "for_path".into(),
        message,
    })?;
    let target = Path::new(path);
    let mut matched = Vec::new();
    for ws in list_workspaces()? {
        if ws.state != WorkspaceState::Active {
            continue;
        }
        let view = get(&ws.id)?;
        if view.tags.iter().any(|tag| tag.covers(target)) {
            matched.push(view.workspace);
        }
    }
    Ok(matched)
}

/// Return all active Workspaces containing the canonical `ObjectRef` (`workspace.observe`).
pub fn for_object(object: &ObjectRef) -> Result<Vec<Workspace>, BridgeError> {
    let target_uri = objects::format_reference(object).map_err(|e| BridgeError::Decode {
        app: "__workspace".into(),
        verb: "for_object".into(),
        message: e.to_string(),
    })?;
    let mut matched = Vec::new();
    for ws in list_workspaces()? {
        if ws.state != WorkspaceState::Active {
            continue;
        }
        let view = get(&ws.id)?;
        let found = view.objects.iter().any(|m| {
            objects::format_reference(&m.object)
                .map(|u| u == target_uri)
                .unwrap_or(false)
        });
        if found {
            matched.push(view.workspace);
        }
    }
    Ok(matched)
}

/// Create a new Workspace (`workspace.observe` + `workspace.manage`).
pub fn create(
    name: &str,
    description: &str,
    context: &str,
) -> Result<WorkspaceView, BridgeError> {
    change(json!({
        "action": "create",
        "draft": { "name": name, "description": description, "context": context },
    }))
}

/// Update selected fields of a Workspace against its current revision.
pub fn update(id: &str, patch: WorkspacePatch<'_>) -> Result<WorkspaceView, BridgeError> {
    let current = get(id)?.workspace;
    change(json!({
        "action": "update",
        "id": id,
        "expected_revision": current.revision,
        "draft": {
            "name": patch.name.unwrap_or(&current.name),
            "description": patch.description.unwrap_or(&current.description),
            "context": patch.context.unwrap_or(&current.context),
        },
    }))
}

/// Archive or restore a Workspace.
pub fn archive(id: &str, archived: bool) -> Result<WorkspaceView, BridgeError> {
    let revision = get(id)?.workspace.revision;
    change(json!({
        "action": "archive",
        "id": id,
        "expected_revision": revision,
        "archived": archived,
    }))
}

/// Share an absolute file or folder path read-only with a Workspace.
pub fn share_path(id: &str, path: &str) -> Result<WorkspaceView, BridgeError> {
    validate_share_path(path).map_err(|message| BridgeError::Decode {
        app: "__workspace".into(),
        verb: "share_path".into(),
        message,
    })?;
    let revision = get(id)?.workspace.revision;
    change(json!({
        "action": "tag",
        "id": id,
        "expected_revision": revision,
        "path": path,
    }))
}

/// Remove a shared path from a Workspace by its `share_id` (`tag.id`).
pub fn unshare_path(id: &str, share_id: &str) -> Result<WorkspaceView, BridgeError> {
    let revision = get(id)?.workspace.revision;
    change(json!({
        "action": "untag",
        "id": id,
        "expected_revision": revision,
        "tag_id": share_id,
    }))
}

/// Share an App object reference (e.g. a Yu Mail message or Calendar event) with a Workspace.
pub fn share_object(id: &str, object: &ObjectRef) -> Result<WorkspaceView, BridgeError> {
    objects::validate(object).map_err(|e| BridgeError::Decode {
        app: "__workspace".into(),
        verb: "share_object".into(),
        message: e.to_string(),
    })?;
    let revision = get(id)?.workspace.revision;
    change(json!({
        "action": "attach_object",
        "id": id,
        "expected_revision": revision,
        "object": object,
    }))
}

/// Remove an App object member from a Workspace by its `member_id`.
pub fn unshare_object(id: &str, member_id: &str) -> Result<WorkspaceView, BridgeError> {
    let revision = get(id)?.workspace.revision;
    change(json!({
        "action": "detach_object",
        "id": id,
        "expected_revision": revision,
        "member_id": member_id,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_offer_validates_paths_objects_and_bounds() {
        let obj = ObjectRef {
            app_id: "email".into(),
            object_type: "mail-message".into(),
            object_id: "msg-9".into(),
            revision: None,
        };
        let encoded = encode_offer(&["/home/u/doc.md".into()], &[obj]).unwrap();
        assert_eq!(encoded.get("intent"), Some(&json!("workspace_share")));
        assert_eq!(encoded.get("paths"), Some(&json!(["/home/u/doc.md"])));
        assert_eq!(
            encoded.get("objects"),
            Some(&json!(["app://email/mail-message?id=msg-9"]))
        );

        assert!(encode_offer(&[], &[]).is_err());
        assert!(encode_offer(&["relative/path".into()], &[]).is_err());
    }

    #[test]
    fn resource_tag_covers_exact_file_and_directory_descendants() {
        let dir_tag = ResourceTag {
            id: "1".into(),
            workspace_id: "w".into(),
            path: "/home/u/project".into(),
            kind: ResourceKind::Directory,
            created_at: "2026-01-01T00:00:00Z".into(),
        };
        assert!(dir_tag.covers(Path::new("/home/u/project/spec.md")));
        assert!(!dir_tag.covers(Path::new("/home/u/project-other/spec.md")));
    }
}
