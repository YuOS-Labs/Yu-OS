//! Controlled App→App calls through the Yu OS App Gateway.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::BridgeError;

pub const MAX_REQUEST_BYTES: usize = 256 * 1024;

/// Invoke a declared `<app_id>/<tool>` target through the OS App Gateway.
pub fn call(
    app_id: &str,
    tool: &str,
    arguments: Option<Value>,
    assertions: Option<&BTreeMap<String, String>>,
) -> Result<Value, BridgeError> {
    let mut req = json!({
        "app_id": app_id,
        "tool": tool,
        "arguments": arguments.unwrap_or_else(|| json!({})),
    });
    if let Some(assertions) = assertions.filter(|m| !m.is_empty()) {
        req["assertions"] = json!(assertions);
    }
    let encoded = req.to_string();
    if encoded.len() > MAX_REQUEST_BYTES {
        return Err(BridgeError::Decode {
            app: "__app_call".into(),
            verb: "call".into(),
            message: "App call request exceeds 256 KiB".into(),
        });
    }
    crate::yu_call_json_with_stdin("__app_call", "call", ["__app_call"], encoded.as_bytes())
}
