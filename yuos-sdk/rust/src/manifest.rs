//! Coarse permission validation for Yu OS App manifests.
use std::collections::HashSet;
use serde_json::Value;

pub const VALID_PERMISSIONS: &[&str] = &[
    "network",
    "background",
    "usb",
    "printing",
    "files",
    "camera",
    "microphone",
    "location",
    "bluetooth",
    "contacts",
    "calendar",
    "calendar-invitations",
    "calendar-write",
    "screen",
    "notifications",
    "apps",
    "clipboard",
    "ai",
    "browser",
    "full-disk",
    "accessibility",
    "input-monitoring",
];

pub fn validate_permissions(manifest: &Value) -> Result<(), String> {
    let object = manifest
        .as_object()
        .ok_or_else(|| "App manifest must be a JSON object".to_string())?;
    let Some(perms) = object.get("permissions") else {
        return Ok(());
    };
    let perms = perms
        .as_array()
        .ok_or_else(|| "App manifest `permissions` must be an array".to_string())?;
    let mut seen = HashSet::new();
    for entry in perms {
        let Some(name) = entry.as_str().filter(|name| VALID_PERMISSIONS.contains(name)) else {
            return Err(format!("unknown or invalid permission `{entry}`"));
        };
        if !seen.insert(name) {
            return Err(format!("permission `{name}` is declared twice"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/manifest.rs"));
}
