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

fn collect(value: &Value) -> Option<Vec<String>> {
    let mut paths: Vec<String> = Vec::new();
    for item in value.as_array()? {
        let path = item.as_str().filter(|path| {
            path.starts_with('/')
                && path.len() <= MAX_PATH_BYTES
                && !path.chars().any(char::is_control)
        })?;
        if !paths.iter().any(|known| known == path) {
            paths.push(path.to_string());
        }
    }
    (!paths.is_empty() && paths.len() <= MAX_PATHS).then_some(paths)
}

pub(crate) fn from_context(context: &str) -> Request {
    let Ok(value) = serde_json::from_str::<Value>(context) else {
        return Request::NotShare;
    };
    if value.get("intent").and_then(Value::as_str) != Some(INTENT) {
        return Request::NotShare;
    }
    value
        .get("paths")
        .and_then(collect)
        .map_or(Request::Invalid, Request::Paths)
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
