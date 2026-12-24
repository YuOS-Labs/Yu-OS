//! The owner's monthly AI limit for one App.
//!
//! Lives at `$HOME/.config/yuos/apps/<app_id>.json`, and is normally absent.
//! Whether an App may use AI at all is its `ai` permission, not this file.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::paths;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct UserOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<AiOverride>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct AiOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<AiBudgetOverride>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct AiBudgetOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_units: Option<u64>,
}

/// Path the loader checks. Absent file is normal.
pub fn override_path(app_id: &str) -> PathBuf {
    paths::user_app_override_path(app_id)
}

/// Read the override file for an app. Returns `Ok(None)` when the
/// file does not exist (the normal case); returns `Err` only when a
/// present file fails to parse or read.
pub fn load(app_id: &str) -> Result<Option<UserOverride>, String> {
    let path = override_path(app_id);
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    let parsed: UserOverride = serde_json::from_str(&raw)
        .map_err(|e| format!("parse {}: {e}", path.display()))?;
    Ok(Some(parsed))
}

pub(super) fn monthly_limit(ovr: Option<&UserOverride>) -> u64 {
    ovr.and_then(|value| value.ai.as_ref())
        .and_then(|ai| ai.budget)
        .and_then(|budget| budget.monthly_units)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/ai/overrides.rs"
    ));
}
