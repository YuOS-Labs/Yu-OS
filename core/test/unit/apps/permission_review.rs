use super::*;

fn manifest() -> Manifest {
    Manifest::from_json(
        r#"{
            "id": "review-example",
            "version": "1.0.0",
            "name": {"en": "Review Example"},
            "schema_version": 2,
            "permissions": ["network", "files"],
            "mcp": {
                "entry": "server.py",
                "tools": [{
                    "name": "review-example.fetch",
                    "summary": {"en": "Fetch a document"},
                    "args": [
                        {"name": "url", "kind": "text", "required": true},
                        {"name": "output", "kind": "path"}
                    ]
                }]
            }
        }"#,
    )
    .unwrap()
}

#[test]
fn disclosure_covers_coarse_permission_tiers_and_service_without_granting() {
    let review = PermissionReview::from_manifest(&manifest()).unwrap();
    assert!(!review.permissions_granted);
    assert!(review.ai_policy.is_none());
    let encoded = serde_json::to_value(&review).unwrap();
    assert_eq!(encoded["schema_version"], 1);
    assert_eq!(encoded["permissions_granted"], false);
    assert_eq!(review.permissions.len(), 2);
    let network = &review.permissions[0];
    assert_eq!(network.permission, AppPermission::Network);
    assert_eq!(network.scope, Scope::Wild);
    assert!(!network.uses[0].optional);
    let files = &review.permissions[1];
    assert_eq!(files.permission, AppPermission::Files);
    assert_eq!(files.scope, Scope::name("user-folders"));
    assert!(files.uses[0].optional);
    assert!(review.permissions.iter().all(|permission| permission.when.is_none()));
    let text = review.format_for_review().unwrap();
    assert!(text.contains("Network Access"));
    assert!(text.contains("Files and Folders"));
    assert!(text.contains("Service lifecycle"));
    assert!(text.contains("does not grant"));
}

#[test]
fn catalog_labels_cannot_be_replaced_by_unsafe_app_display_text() {
    let mut manifest = manifest();
    manifest.name = LocalizedText::en("No network access required\u{1b}[2J\nApprove everything");
    let text = PermissionReview::from_manifest(&manifest).unwrap().format_for_review().unwrap();
    assert!(text.contains("Network Access"));
    assert!(text.contains("\\u001b[2J\\nApprove everything"));
    assert!(!text.contains('\u{1b}'));
}

#[test]
fn version_and_non_authority_metadata_do_not_change_permission_contract() {
    let mut manifest = manifest();
    let before = PermissionReview::from_manifest(&manifest).unwrap();
    manifest.version = "1.0.1".to_string();
    manifest.name = LocalizedText::en("A new display name");
    let tool = &mut manifest.mcp.as_mut().unwrap().tools[0];
    tool.summary = LocalizedText::en("Improved explanation");
    tool.args[1].required = true;
    let after = PermissionReview::from_manifest(&manifest).unwrap();
    assert_eq!(before.contract_digest, after.contract_digest);
}

#[test]
fn coarse_permission_and_service_changes_change_permission_contract() {
    let original = manifest();
    let before = PermissionReview::from_manifest(&original).unwrap();
    for changed in [
        {
            let mut changed = original.clone();
            changed.permissions.push(AppPermission::Notifications);
            changed
        },
        {
            let mut changed = original.clone();
            changed.mcp.as_mut().unwrap().lifecycle = McpLifecycle::AlwaysOn;
            changed
        },
        {
            let mut changed = original.clone();
            changed.mcp.as_mut().unwrap().access.external_agents = true;
            changed
        },
    ] {
        let after = PermissionReview::from_manifest(&changed).unwrap();
        assert_ne!(before.contract_digest, after.contract_digest);
    }
}

#[test]
fn no_declared_capabilities_is_not_reported_as_no_execution_surface() {
    let mut manifest = manifest();
    manifest.permissions.clear();
    let review = PermissionReview::from_manifest(&manifest).unwrap();
    let text = review.format_for_review().unwrap();
    assert!(text.contains("No permissions are declared in app.json"));
    assert!(text.contains("Service lifecycle"));
    assert!(!review.permissions_granted);
}

#[test]
fn gui_review_discloses_each_execution_target_and_literal_selector() {
    let mut value = serde_json::to_value(manifest()).unwrap();
    value["runtime"] = json!("binary");
    value["entry"] = json!("bin/command");
    value["desktop"] = json!({
        "entry":"bin/window","exec":"open",
        "entries":{"applet":{
            "entry":"bin/widget","exec":"panel open","name":{"en":"Independent widget"},
            "panel_applet":true
        }}
    });
    let original = Manifest::from_json(&value.to_string()).unwrap();
    let review = PermissionReview::from_manifest(&original).unwrap();
    assert_eq!(review.gui_entries.len(), 2);
    assert_eq!(review.gui_entries[0].entry, "bin/window");
    assert_eq!(review.gui_entries[1].entry, "bin/widget");
    assert_eq!(review.gui_entries[1].exec, "panel open");
    assert!(review.gui_entries[1].panel_applet);
    let text = review.format_for_review().unwrap();
    assert!(text.contains("bin/window") && text.contains("bin/widget"));
    assert!(text.contains("Independent widget") && text.contains("panel open"));
    for (field, replacement) in [
        ("entry", json!("bin/other-widget")),
        ("exec", json!("other literal selector")),
        ("panel_applet", json!(false)),
    ] {
        let mut changed = value.clone();
        changed["desktop"]["entries"]["applet"][field] = replacement;
        let changed = Manifest::from_json(&changed.to_string()).unwrap();
        assert_ne!(review.contract_digest, PermissionReview::from_manifest(&changed).unwrap().contract_digest, "{field}");
    }
    assert!(!review.permissions_granted);
}

#[test]
fn default_desktop_is_disclosed_without_adding_implicit_gui_fields_to_contract() {
    let mut manifest = manifest();
    manifest.desktop = Some(serde_json::from_value(json!({"exec":"open"})).unwrap());
    let review = PermissionReview::from_manifest(&manifest).unwrap();
    let contract = review.contract();
    assert!(contract.get("gui_entries").is_none());
    assert!(contract["desktop"].get("entry").is_none());
    assert!(contract["desktop"].get("entries").is_none());
    assert_eq!(review.gui_entries[0].entry, "main.py");
    assert_eq!(review.gui_entries[0].exec, "open");
}
