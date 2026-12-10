use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{is_valid_id, ManifestError};
use crate::i18n::LocalizedText;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    pub label: LocalizedText,
    pub sizes: Vec<WidgetSize>,
    pub provider: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub actions: BTreeMap<String, WidgetAction>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WidgetAction {
    pub label: LocalizedText,
    pub tool: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetSize {
    Small,
    Medium,
    Large,
}

pub(super) fn validate(
    widgets: &BTreeMap<String, Widget>,
    mcp: Option<&super::McpService>,
) -> Result<(), ManifestError> {
    let invalid = |widget: &str, detail| ManifestError::WidgetInvalid {
        widget: widget.into(),
        detail,
    };
    let tools: BTreeSet<&str> = mcp
        .into_iter()
        .flat_map(|service| service.tools.iter().map(|tool| tool.name.as_str()))
        .collect();
    if widgets.len() > 16 {
        return Err(invalid("widgets", "at most 16 declarations are allowed"));
    }
    for (id, widget) in widgets {
        if id.len() > 64 || !is_valid_id(id) {
            return Err(invalid(
                id,
                "ID must match [a-z][a-z0-9_-]* and fit 64 bytes",
            ));
        }
        if !widget.label.has_english()
            || widget.label.iter().count() > 32
            || widget.label.iter().any(|(_, text)| {
                text.len() > 240 || text.trim().is_empty() || text.chars().any(char::is_control)
            })
        {
            return Err(invalid(
                id,
                "label requires English and at most 32 nonblank translations of up to 240 bytes without controls",
            ));
        }
        if widget.sizes.is_empty()
            || widget.sizes.len() > 3
            || widget.sizes.iter().collect::<BTreeSet<_>>().len() != widget.sizes.len()
        {
            return Err(invalid(id, "sizes must contain 1 to 3 distinct sizes"));
        }
        if !super::is_valid_mcp_tool_name(&widget.provider) || !tools.contains(widget.provider.as_str()) {
            return Err(invalid(id, "provider must reference a declared MCP tool"));
        }
        if widget.actions.len() > 16 {
            return Err(invalid(id, "at most 16 actions are allowed"));
        }
        for (action_id, action) in &widget.actions {
            if action_id.len() > 64 || !is_valid_id(action_id) {
                return Err(invalid(
                    id,
                    "action IDs must match [a-z][a-z0-9_-]* and fit 64 bytes",
                ));
            }
            if !action.label.has_english()
                || action.label.iter().count() > 32
                || action.label.iter().any(|(_, text)| {
                    text.len() > 240 || text.trim().is_empty() || text.chars().any(char::is_control)
                })
            {
                return Err(invalid(
                    id,
                    "action labels require English and at most 32 nonblank translations of up to 240 bytes without controls",
                ));
            }
            if !super::is_valid_mcp_tool_name(&action.tool) || !tools.contains(action.tool.as_str()) {
                return Err(invalid(
                    id,
                    "actions must reference declared MCP tools",
                ));
            }
        }
    }
    Ok(())
}
