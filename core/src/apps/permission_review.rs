//! App permission disclosure, not permission grants or publisher trust.
//! Consumers must authenticate the manifest before presenting this review.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::caps::manifest::{
    AiPolicy, Arg, Desktop, Manifest, McpAccess, McpLifecycle, NeedCondition, Runtime,
};
use crate::caps::{AppPermission, Risk, Scope, Verb};
use crate::i18n::LocalizedText;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PermissionUse {
    pub entry: String,
    pub purpose: LocalizedText,
    pub arguments: Vec<Arg>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub optional: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RequestedPermission {
    pub permission: AppPermission,
    pub verb: Verb,
    pub label: String,
    pub description: String,
    pub risk: Risk,
    pub scope: Scope,
    pub when: Option<NeedCondition>,
    pub uses: Vec<PermissionUse>,
}

impl RequestedPermission {
    pub(crate) fn requests_install_ai(&self) -> bool {
        self.permission == AppPermission::Ai
    }

    pub(crate) fn requests_configured_gui_ai(&self) -> bool {
        self.permission == AppPermission::Ai
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceDisclosure {
    pub lifecycle: McpLifecycle,
    pub access: McpAccess,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuiDisclosure {
    pub name: Option<String>,
    pub label: LocalizedText,
    pub runtime: Runtime,
    pub entry: String,
    pub exec: String,
    pub panel_applet: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PermissionReview {
    pub schema_version: u32,
    pub app_id: String,
    pub app_version: String,
    pub name: LocalizedText,
    pub permissions: Vec<RequestedPermission>,
    pub ai_policy: Option<AiPolicy>,
    pub service: Option<ServiceDisclosure>,
    pub desktop: Option<Desktop>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gui_entries: Vec<GuiDisclosure>,
    /// Exact other-App MCP tools this App declares it calls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub app_calls: Vec<String>,
    /// This App's tools that other Apps may call, keyed by tool name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub app_access: BTreeMap<String, crate::caps::manifest::McpAppAccess>,
    pub contract_digest: String,
    pub permissions_granted: bool,
}

impl PermissionReview {
    pub(crate) fn requests_install_ai(&self) -> bool {
        self.permissions.iter().any(|permission| permission.requests_install_ai())
    }

    pub fn from_manifest(manifest: &Manifest) -> Result<Self, String> {
        let mut permissions = Vec::with_capacity(manifest.permissions.len());
        for &perm in &manifest.permissions {
            let rep = perm.representative_cap();
            permissions.push(RequestedPermission {
                permission: perm,
                verb: rep.verb,
                label: perm.label().to_string(),
                description: perm.description().to_string(),
                risk: perm.risk(),
                scope: rep.scope,
                when: None,
                uses: vec![PermissionUse {
                    entry: perm.tier().as_str().to_string(),
                    purpose: LocalizedText::en(perm.description()),
                    arguments: Vec::new(),
                    optional: perm.tier() != crate::caps::PermissionTier::Entitlement,
                }],
            });
        }
        let mut gui_entries = Vec::new();
        if let Some(desktop) = &manifest.desktop {
            for name in std::iter::once(None).chain(desktop.entries.keys().map(|name| Some(name.as_str()))) {
                let selected = manifest.gui_entry(name)?;
                gui_entries.push(GuiDisclosure {
                    name: selected.name.map(str::to_string),
                    label: selected.label.clone(),
                    runtime: manifest.runtime,
                    entry: selected.entry.to_string(),
                    exec: selected.exec.to_string(),
                    panel_applet: selected.panel_applet,
                });
            }
        }
        let mut review = Self {
            schema_version: 1,
            app_id: manifest.id.clone(),
            app_version: manifest.version.clone(),
            name: manifest.name.clone(),
            permissions,
            ai_policy: manifest.ai.clone(),
            service: manifest.mcp.as_ref().map(|service| ServiceDisclosure {
                lifecycle: service.lifecycle,
                access: service.access.clone(),
            }),
            desktop: manifest.desktop.clone(),
            gui_entries,
            app_calls: manifest.app_calls.clone(),
            app_access: manifest
                .mcp
                .iter()
                .flat_map(|service| &service.tools)
                .filter_map(|tool| Some((tool.name.clone(), tool.app_access.clone()?)))
                .collect(),
            contract_digest: String::new(),
            permissions_granted: false,
        };
        let contract = serde_json::to_vec(&review.contract())
            .map_err(|error| format!("serialize App permission contract: {error}"))?;
        review.contract_digest = format!("sha256:{:x}", Sha256::digest(contract));
        Ok(review)
    }

    fn contract(&self) -> Value {
        let permissions: Vec<Value> = self
            .permissions
            .iter()
            .map(|permission| {
                json!({
                    "permission": permission.permission,
                    "verb": permission.verb,
                    "scope": permission.scope,
                })
            })
            .collect();
        let mut contract = json!({
            "schema_version": self.schema_version,
            "app_id": self.app_id,
            "permissions": permissions,
            "ai_policy": self.ai_policy,
            "service": self.service,
            "desktop": self.desktop,
        });
        if self.desktop.as_ref().is_some_and(|desktop| {
            desktop.entry.is_some() || !desktop.entries.is_empty()
        }) {
            contract["gui_entries"] = json!(self.gui_entries);
        }
        if !self.app_calls.is_empty() {
            contract["app_calls"] = json!(self.app_calls);
        }
        if !self.app_access.is_empty() {
            contract["app_access"] = json!(self.app_access);
        }
        contract
    }

    pub fn format_for_review(&self) -> Result<String, String> {
        let quote = |value: &str| {
            serde_json::to_string(value)
                .map_err(|error| format!("format App permission text: {error}"))
        };
        let mut text = format!(
            "\nApp permission requests: {} ({}) version {}\n",
            quote(self.name.current())?,
            quote(&self.app_id)?,
            quote(&self.app_version)?,
        );
        text.push_str("Installing this App does not grant privacy or settings-only permissions.\n");
        if self.permissions.is_empty() {
            text.push_str("No permissions are declared in app.json.\n");
        }
        for permission in &self.permissions {
            text.push_str(&format!(
                "\n- [{}] {} ({})\n  {}\n",
                permission.risk.as_str(),
                permission.label,
                permission.permission,
                permission.description,
            ));
        }
        if let Some(service) = &self.service {
            text.push_str(&format!(
                "\nService lifecycle: {}\nSystem Agent MCP enabled: {}\n",
                serde_json::to_string(&service.lifecycle)
                    .map_err(|error| format!("format App lifecycle: {error}"))?,
                service.access.system_agent,
            ));
        }
        for call in &self.app_calls {
            text.push_str(&format!("\nCalls another App's tool: {}\n", quote(call)?));
        }
        for (tool, access) in &self.app_access {
            text.push_str(&format!(
                "\nTool {} may be called by Apps: {}\n",
                quote(tool)?,
                serde_json::to_string(access)
                    .map_err(|error| format!("format App access: {error}"))?,
            ));
        }
        if let Some(desktop) = &self.desktop {
            text.push_str(&format!(
                "\nDesktop entry requested. File types: {}\n",
                serde_json::to_string(&desktop.mime_types)
                    .map_err(|error| format!("format App file types: {error}"))?,
            ));
        }
        for gui in &self.gui_entries {
            text.push_str(&format!(
                "\nGUI {} - App's name: {}\n  Runtime: {}\n  Package entry: {}\n  Literal selector: {}\n",
                quote(gui.name.as_deref().unwrap_or("(default)"))?,
                quote(gui.label.current())?,
                gui.runtime.as_str(),
                quote(&gui.entry)?,
                quote(&gui.exec)?,
            ));
        }
        if let Some(policy) = &self.ai_policy {
            text.push_str(&format!(
                "\nAI policy (requires separate consent):\n{}\n",
                serde_json::to_string_pretty(policy)
                    .map_err(|error| format!("format App AI policy: {error}"))?,
            ));
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/apps/permission_review.rs"
    ));
}
