//! Built-in tools: side-effect-free utilities included with every agent.
//!
//! Phase 1 keeps this list minimal — these tools exist mostly so the runtime
//! can be exercised end-to-end without exposing the system. Real yuos-primitive
//! proxies (fs/exec/proc/net/web/sandbox/checkpoint/...) land in Phase 2.

use async_trait::async_trait;
use serde_json::json;

use super::{
    ExtensionProposalExecution, ExtensionProposalPolicy, ExtensionProposalPreparation, Tool,
    ToolResult,
};

/// `echo` — return the input text unchanged. Useful for tool-loop sanity tests.
pub struct Echo;

#[async_trait]
impl Tool for Echo {
    fn name(&self) -> &str {
        "echo"
    }

    fn description(&self) -> &str {
        "Return the provided text unchanged. Useful for testing the tool loop."
    }

    fn input_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "text": {
                    "type": "string",
                    "description": "Text to echo back."
                }
            },
            "required": ["text"]
        })
    }

    async fn exec(&self, input: serde_json::Value) -> ToolResult {
        match input.get("text").and_then(|v| v.as_str()) {
            Some(text) => ToolResult::ok(text.to_string()),
            None => ToolResult::err("missing required field: text"),
        }
    }

    fn parallel_safe(&self) -> bool {
        // Pure function: returns its argument. Trivially safe to
        // run concurrently with anything.
        true
    }
}

/// Resolve the host's IANA timezone name (e.g. `America/Los_Angeles`).
pub(crate) fn local_timezone_name() -> Option<String> {
    if let Ok(tz) = std::env::var("TZ") {
        let trimmed = tz.trim().trim_start_matches(':');
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Ok(target) = std::fs::read_link("/etc/localtime") {
        let s = target.to_string_lossy();
        if let Some((_, zone)) = s.split_once("zoneinfo/") {
            let trimmed = zone.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if let Ok(raw) = std::fs::read_to_string("/etc/timezone") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// `now` — return the user's current local date and time with timezone info.
pub struct Now;

#[async_trait]
impl Tool for Now {
    fn name(&self) -> &str {
        "now"
    }

    fn description(&self) -> &str {
        "Return the user's current local date and time in RFC 3339 format with timezone offset, weekday, and timezone name."
    }

    fn input_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    fn extension_proposal_policy(&self) -> Option<ExtensionProposalPolicy> {
        Some(ExtensionProposalPolicy {
            policy_id: "builtin.now/v1",
            execution: ExtensionProposalExecution::Cooperative,
        })
    }

    fn prepare_extension_proposal(
        &self,
        input: serde_json::Value,
    ) -> Result<ExtensionProposalPreparation, String> {
        let object = input
            .as_object()
            .ok_or_else(|| "now input must be an object".to_string())?;
        if !object.is_empty() {
            return Err("now input does not accept fields".to_string());
        }
        Ok(ExtensionProposalPreparation {
            canonical_input: serde_json::json!({}),
            required_capability: crate::caps::Cap::new(
                crate::caps::Verb::SYS_OBSERVE,
                crate::caps::Scope::name("time"),
            ),
        })
    }

    async fn exec(&self, _input: serde_json::Value) -> ToolResult {
        let local = chrono::Local::now();
        let mut payload = json!({
            "local_time": local.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            "weekday": local.format("%A").to_string(),
            "utc_offset": local.format("%:z").to_string(),
            "utc_time": local
                .with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        });
        if let Some(tz) = local_timezone_name() {
            payload["timezone"] = json!(tz);
        }
        ToolResult::ok(payload.to_string())
    }

    fn parallel_safe(&self) -> bool {
        // Read-only clock query; no side effects.
        true
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/tools/builtin.rs"
    ));
}
