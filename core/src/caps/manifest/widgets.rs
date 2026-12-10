use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{ManifestError, is_valid_id};
use crate::i18n::LocalizedText;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    pub label: LocalizedText,
    pub sizes: Vec<WidgetSize>,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_uri: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub actions: BTreeMap<String, WidgetAction>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WidgetAction {
    pub label: LocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetSize {
    Small,
    Medium,
    Large,
}

pub(super) fn validate(
    app_id: &str,
    widgets: &BTreeMap<String, Widget>,
    objects: &BTreeMap<String, super::ObjectType>,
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
        if !super::is_valid_mcp_tool_name(&widget.provider)
            || !tools.contains(widget.provider.as_str())
        {
            return Err(invalid(id, "provider must reference a declared MCP tool"));
        }
        if let Some(desktop_id) = &widget.desktop_id {
            if !yuos_display_control::wire::valid_desktop_id(desktop_id) {
                return Err(invalid(id, "desktop_id must be a valid desktop entry ID"));
            }
        }
        if let Some(uri) = &widget.home_uri {
            if widget.desktop_id.is_none() || !valid_link(app_id, objects, uri) {
                return Err(invalid(
                    id,
                    "home_uri requires desktop_id and must target this App",
                ));
            }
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
            let is_tool = action
                .tool
                .as_deref()
                .is_some_and(|tool| super::is_valid_mcp_tool_name(tool) && tools.contains(tool));
            let is_link = action
                .uri
                .as_deref()
                .is_some_and(|uri| widget.desktop_id.is_some() && valid_route(app_id, uri));
            if is_tool == is_link {
                return Err(invalid(
                    id,
                    "each action must reference exactly one declared MCP tool or same-App route",
                ));
            }
        }
    }

    Ok(())
}

pub(super) fn valid_link(
    app_id: &str,
    objects: &BTreeMap<String, super::ObjectType>,
    uri: &str,
) -> bool {
    if let Some(reference) = uri.strip_prefix("app://") {
        return yuos_sdk::objects::parse_reference(uri)
            .ok()
            .is_some_and(|value| {
                value.app_id == app_id
                    && objects.contains_key(&value.object_type)
                    && reference.starts_with(&format!("{app_id}/"))
            });
    }
    valid_route(app_id, uri)
}

fn valid_route(app_id: &str, uri: &str) -> bool {
    let Some(route) = uri.strip_prefix(&format!("yuos-app://{app_id}/")) else {
        return false;
    };
    !route.is_empty()
        && route.len() <= 240
        && route.split('/').all(|segment| {
            !segment.is_empty()
                && segment.as_bytes()[0].is_ascii_lowercase()
                && segment.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'-' | b'_')
                })
        })
}
