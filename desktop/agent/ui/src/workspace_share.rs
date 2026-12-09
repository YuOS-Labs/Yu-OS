//! Hand-off of paths an App asks to share with a Workspace.
//!
//! The paths are untrusted suggestions. They only pre-fill the owner's own
//! sharing form; nothing is shared until the owner selects a Workspace and
//! confirms it at the displayed revision, and the broker verifies every path.

use serde_json::Value;

/// Intent carried in the Ask Yu context an App hands to the Agent UI.
pub(crate) const INTENT: &str = "workspace_share";
pub(crate) const MAX_PATHS: usize = 16;
const MAX_PATH_BYTES: usize = 4096;
const COMMAND: &str = "workspace-share";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Request {
    /// An ordinary Ask Yu context.
    NotShare,
    /// A share request with no usable paths.
    Invalid,
    Paths(Vec<String>),
}

fn collect_item(item: &Value) -> Option<String> {
    if let Some(s) = item.as_str() {
        if s.starts_with("app://") {
            return yuos_agent_protocol::workspaces::WorkspaceObjectRef::parse_uri(s)
                .ok()?
                .canonical_uri()
                .ok();
        }
        return (s.starts_with('/') && s.len() <= MAX_PATH_BYTES && !s.chars().any(char::is_control))
            .then(|| s.to_string());
    }
    let obj: yuos_agent_protocol::workspaces::WorkspaceObjectRef = serde_json::from_value(item.clone()).ok()?;
    obj.validate().ok()?;
    obj.canonical_uri().ok()
}

fn collect(value: &Value) -> Option<Vec<String>> {
    let mut items: Vec<String> = Vec::new();
    for item in value.as_array()? {
        let parsed = collect_item(item)?;
        if !items.iter().any(|known| known == &parsed) {
            items.push(parsed);
        }
    }
    (!items.is_empty() && items.len() <= MAX_PATHS).then_some(items)
}

pub(crate) fn from_context(context: &str) -> Request {
    let Ok(value) = serde_json::from_str::<Value>(context) else {
        return Request::NotShare;
    };
    if value.get("intent").and_then(Value::as_str) != Some(INTENT) {
        return Request::NotShare;
    }
    let mut combined: Vec<String> = Vec::new();
    for key in ["paths", "objects"] {
        if let Some(arr) = value.get(key) {
            let Some(part) = collect(arr) else {
                if arr.as_array().is_none_or(|a| !a.is_empty()) {
                    return Request::Invalid;
                }
                continue;
            };
            for entry in part {
                if !combined.contains(&entry) {
                    combined.push(entry);
                }
            }
        }
    }
    if combined.is_empty() || combined.len() > MAX_PATHS {
        Request::Invalid
    } else {
        Request::Paths(combined)
    }
}

/// One line for the running Agent window's private control socket.
pub(crate) fn command(paths: &[String]) -> String {
    format!("{COMMAND} {}\n", Value::from(paths.to_vec()))
}

/// Parse a control-socket line; `None` when it is not a valid share command.
pub(crate) fn parse_command(line: &str) -> Option<Vec<String>> {
    let argument = line.strip_prefix(COMMAND)?;
    collect(&serde_json::from_str(argument.trim()).ok()?)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/workspace_share.rs"
    ));
}
