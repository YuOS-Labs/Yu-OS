use serde_json::{Value, json};

use super::authority::Decision;
use super::client_identity::ClientIdentity;
use super::protocol::BrokerError;
use super::state::DaemonState;

pub async fn catalog(
    _params: Value,
    client: &ClientIdentity,
    authority: &Decision,
) -> Result<Value, BrokerError> {
    require_desktop_shell(client, authority)?;
    tokio::task::spawn_blocking(catalog_inner)
        .await
        .map_err(|error| BrokerError::unavailable(error.to_string()))?
        .map_err(BrokerError::unavailable)
}

pub async fn call(
    state: &DaemonState,
    params: Value,
    client: &ClientIdentity,
    authority: &Decision,
) -> Result<Value, BrokerError> {
    require_desktop_shell(client, authority)?;
    let app_id = required_string(&params, "app_id")?;
    let widget_id = required_string(&params, "widget_id")?;
    let action_id = optional_string(&params, "action_id")?;
    let open_uri = optional_string(&params, "open_uri")?;
    let open_home = params
        .get("open_home")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let arguments = params
        .get("arguments")
        .filter(|value| value.is_object())
        .ok_or_else(|| BrokerError::authorization("Widget arguments must be an object"))?;
    if open_home && (open_uri.is_some() || action_id.is_some()) {
        return Err(BrokerError::authorization(
            "Widget home opens cannot include a route or action",
        ));
    }

    if open_home || open_uri.is_some() {
        if action_id.is_some()
            || !arguments
                .as_object()
                .is_some_and(|object| object.is_empty())
        {
            return Err(BrokerError::authorization(
                "Widget links cannot include action arguments",
            ));
        }
        let app = super::app_sessions::installed_app(&app_id)?;
        let widget = app
            .manifest
            .widgets
            .get(&widget_id)
            .ok_or_else(|| BrokerError::authorization("App widget is not declared"))?;
        let uri = if open_home {
            widget.home_uri.as_deref()
        } else {
            open_uri.as_deref()
        };
        if let Some(uri) = uri {
            if !crate::caps::manifest::valid_widget_link(&app.manifest, uri) {
                return Err(BrokerError::authorization(
                    "Widget link is not a declared App route or object",
                ));
            }
        }
        let desktop_id = widget
            .desktop_id
            .as_deref()
            .ok_or_else(|| BrokerError::authorization("Widget has no desktop target"))?;
        return super::gui::host_widget_open(desktop_id, uri, client);
    }

    if let Some(action_id) = action_id.as_deref() {
        let app = super::app_sessions::installed_app(&app_id)?;
        let widget = app
            .manifest
            .widgets
            .get(&widget_id)
            .ok_or_else(|| BrokerError::authorization("App widget is not declared"))?;
        let action = widget
            .actions
            .get(action_id)
            .ok_or_else(|| BrokerError::authorization("App widget action is not declared"))?;
        if let Some(uri) = action.uri.as_deref() {
            if !arguments.as_object().is_some_and(serde_json::Map::is_empty) {
                return Err(BrokerError::authorization(
                    "Widget route actions cannot include arguments",
                ));
            }
            if !crate::caps::manifest::valid_widget_link(&app.manifest, uri) {
                return Err(BrokerError::authorization(
                    "Widget action is not a declared App route",
                ));
            }
            let desktop_id = widget
                .desktop_id
                .as_deref()
                .ok_or_else(|| BrokerError::authorization("Widget has no desktop target"))?;
            return super::gui::host_widget_open(desktop_id, Some(uri), client);
        }
    }

    let prepared = super::app_sessions::prepare_widget_app_service_call(
        &app_id,
        &widget_id,
        action_id.as_deref(),
        arguments,
        client,
        authority,
    )?;
    let manager = state
        .app_service_manager()
        .ok_or_else(|| BrokerError::unavailable("App service manager is unavailable"))?;
    let result = manager.call(prepared).await?;
    if result.is_error == Some(true) {
        return Err(BrokerError::execution("Widget provider returned an error"));
    }
    // An action returns whatever its tool returns; the desktop then asks for a new snapshot.
    if action_id.is_some() {
        return Ok(json!({}));
    }
    let snapshot = result
        .structured_content
        .ok_or_else(|| BrokerError::execution("Widget provider omitted structured content"))?;
    yuos_sdk::generated::validate_widget_snapshot(&snapshot)
        .map_err(|error| BrokerError::execution(format!("Invalid widget snapshot: {error}")))?;
    let app = super::app_sessions::installed_app(&app_id).map_err(BrokerError::execution)?;
    if let Some(items) = snapshot.get("items").and_then(Value::as_array) {
        for item in items {
            if let Some(uri) = item.get("link").and_then(Value::as_str) {
                if !crate::caps::manifest::valid_widget_link(&app.manifest, uri) {
                    return Err(BrokerError::execution(
                        "Widget item link is not a declared App route or object",
                    ));
                }
            }
        }
    }
    Ok(snapshot)
}

fn require_desktop_shell(
    client: &ClientIdentity,
    authority: &Decision,
) -> Result<u32, BrokerError> {
    let uid = client.require_uid()?;
    if uid == 0
        || authority.owner_uid() != uid
        || authority.app_id() != Some(yuos_display_registry::SHELL_APP)
        || !authority.is_official()
    {
        return Err(BrokerError::authorization(
            "Desktop widgets require the authenticated Yu OS desktop shell",
        ));
    }
    Ok(uid)
}

fn catalog_inner() -> Result<Value, String> {
    let apps_dir = std::path::PathBuf::from(
        std::env::var("YUOS_APPS_DIR").unwrap_or_else(|_| "/usr/lib/yuos/apps".to_string()),
    );
    let discovery = crate::apps::discover_all(&apps_dir);
    let trust = crate::provenance::trust_store();
    let mut apps = Vec::new();
    for (app_id, app) in discovery.verified {
        if app.manifest.widgets.is_empty() {
            continue;
        }
        let current = app.require_verified().and_then(|package| {
            package
                .assert_current(&trust)
                .map_err(|error| error.to_string())
        });
        if let Err(error) = current {
            tracing::warn!(app = %app_id, %error, "omitting unverified App widgets from desktop catalog");
            continue;
        }
        let widgets = app
            .manifest
            .widgets
            .iter()
            .map(|(id, widget)| {
                let actions = widget
                    .actions
                    .iter()
                    .map(|(action_id, action)| {
                        json!({
                            "id": action_id,
                            "label": action.label,
                            "kind": if action.uri.is_some() { "link" } else { "tool" },
                        })
                    })
                    .collect::<Vec<_>>();
                json!({
                    "id": id,
                    "label": widget.label,
                    "sizes": widget.sizes,
                    "desktop_id": widget.desktop_id,
                    "home_uri": widget.home_uri,
                    "actions": actions,
                })
            })
            .collect::<Vec<_>>();
        apps.push(json!({
            "id": app_id,
            "name": app.manifest.name,
            "icon": app.manifest.icon,
            "widgets": widgets,
        }));
    }
    Ok(json!({"apps": apps}))
}

fn required_string(params: &Value, key: &str) -> Result<String, BrokerError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| BrokerError::authorization(format!("missing or invalid `{key}`")))
}

fn optional_string(params: &Value, key: &str) -> Result<Option<String>, BrokerError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(BrokerError::authorization(format!("invalid `{key}`"))),
    }
}
