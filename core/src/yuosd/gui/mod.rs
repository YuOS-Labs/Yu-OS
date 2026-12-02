//! Authenticated GUI launch custody; display transport is not a permission grant.

#[cfg(target_os = "linux")]
mod broker;
#[cfg(target_os = "linux")]
mod desktop_events;
#[cfg(target_os = "linux")]
mod desktop_review;
#[cfg(target_os = "linux")]
pub(crate) use desktop_review::open_notification_source;
#[cfg(target_os = "linux")]
mod system_settings;
#[cfg(target_os = "linux")]
pub(crate) mod audio;
#[cfg(target_os = "linux")]
pub(crate) mod file_picker;
#[cfg(target_os = "linux")]
pub use file_picker::helper as file_picker_helper;
pub mod inputs;
#[cfg(target_os = "linux")]
mod manager;
#[cfg(target_os = "linux")]
mod output;
#[cfg(target_os = "linux")]
mod proxy;
#[cfg(target_os = "linux")]
pub(crate) mod retirement;
#[cfg(target_os = "linux")]
mod supervision;
#[cfg(target_os = "linux")]
mod selected_read;
#[cfg(target_os = "linux")]
pub(crate) use selected_read::{
    file_read_status, request_file_read, request_file_write, file_write_status, reserve_file_save,
    request_file_create, file_create_status, reserve_file_create,
};
#[cfg(target_os = "linux")]
pub(crate) use supervision::validate_optional_mounts;
#[cfg(target_os = "linux")]
mod transport;
#[cfg(target_os = "linux")]
pub(crate) use manager::*;

#[cfg(target_os = "linux")]
pub(crate) async fn host_system_settings(
    params: serde_json::Value,
    client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    let uid = client
        .require_uid()
        .map_err(crate::yuosd::protocol::BrokerError::authorization)?;
    if crate::yuosd::authority::is_official_caller(client) {
        return system_settings::request(params, uid).await;
    }
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "machine settings require the exact OS-started Settings window",
    ))
}

#[cfg(not(target_os = "linux"))]
pub(crate) async fn host_system_settings(
    _params: serde_json::Value,
    _client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "machine settings require the exact OS-started Settings window",
    ))
}

#[cfg(target_os = "linux")]
pub(crate) async fn host_desktop_launch(
    params: serde_json::Value,
    client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    if crate::yuosd::authority::is_official_caller(client) {
        return desktop_review::host_launch(params, client);
    }
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "desktop menu launches require the exact Root-held private GUI endpoint",
    ))
}

#[cfg(not(target_os = "linux"))]
pub(crate) async fn host_desktop_launch(
    _params: serde_json::Value,
    _client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "desktop menu launches require the exact Root-held private GUI endpoint",
    ))
}

#[cfg(target_os = "linux")]
pub(crate) async fn host_power_review(
    params: serde_json::Value,
    client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    let uid = client
        .require_uid()
        .map_err(crate::yuosd::protocol::BrokerError::authorization)?;
    if crate::yuosd::authority::is_official_caller(client) {
        let power_action = params["power_action"]
            .as_str()
            .unwrap_or("poweroff")
            .to_string();
        let session = params["session"]
            .as_str()
            .unwrap_or("host")
            .to_string();
        crate::yuosd::power::request_power_action(&power_action, uid, &session, None, || Ok(()))
            .await?;
        return Ok(serde_json::json!({"status": "submitted"}));
    }
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "desktop power reviews require the exact Root-held private GUI endpoint",
    ))
}

#[cfg(not(target_os = "linux"))]
pub(crate) async fn host_power_review(
    _params: serde_json::Value,
    _client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "desktop power reviews require the exact Root-held private GUI endpoint",
    ))
}

#[cfg(target_os = "linux")]
pub(crate) async fn host_desktop_lock(
    _params: serde_json::Value,
    client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    if crate::yuosd::authority::is_official_caller(client) {
        let peer = crate::yuosd::app_sessions::gui::kernel_peer(client)
            .map_err(crate::yuosd::protocol::BrokerError::authorization)?;
        let display = yuos_display_registry::registry::Registry::get()
            .map_err(|error| crate::yuosd::protocol::BrokerError::unavailable(error.to_string()))?
            .for_process(&peer)
            .map_err(|error| crate::yuosd::protocol::BrokerError::authorization(error.to_string()))?;
        let control = yuos_display_registry::registry::GuiControl::of(&display)
            .map_err(|error| crate::yuosd::protocol::BrokerError::unavailable(error.to_string()))?;
        control
            .lock(std::time::Instant::now() + std::time::Duration::from_secs(8))
            .map_err(|error| crate::yuosd::protocol::BrokerError::execution(error.to_string()))?;
        return Ok(serde_json::json!({"status": "locked"}));
    }
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "screen locking requires the exact Root-held private GUI endpoint",
    ))
}

#[cfg(not(target_os = "linux"))]
pub(crate) async fn host_desktop_lock(
    _params: serde_json::Value,
    _client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "screen locking requires the exact Root-held private GUI endpoint",
    ))
}

#[cfg(target_os = "linux")]
pub(crate) async fn host_desktop_events(
    params: serde_json::Value,
    client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    if crate::yuosd::authority::is_official_caller(client) {
        let is_shell = params["session"].as_str() == Some("host-desktop-shell")
            || client
                .pid
                .and_then(crate::yuosd::authority::detect_host_official_app_id)
                .as_deref()
                == Some("desktop-shell");
        if is_shell {
            let peer = crate::yuosd::app_sessions::gui::kernel_peer(client)
                .map_err(crate::yuosd::protocol::BrokerError::authorization)?;
            let display = yuos_display_registry::registry::Registry::get()
                .map_err(|error| crate::yuosd::protocol::BrokerError::unavailable(error.to_string()))?
                .for_process(&peer)
                .map_err(|error| crate::yuosd::protocol::BrokerError::unavailable(error.to_string()))?;
            let control = yuos_display_registry::registry::GuiControl::of(&display)
                .map_err(|error| crate::yuosd::protocol::BrokerError::unavailable(error.to_string()))?;
            let mut value = crate::yuosd::desktop::window_snapshot(&control, true)
                .await
                .map_err(crate::yuosd::protocol::BrokerError::execution)?;
            let mut running = Manager::get()
                .and_then(|manager| manager.running_desktop_ids(control.owner_uid, control.epoch))
                .unwrap_or_default();
            if let Some(windows) = value["windows"].as_array() {
                for window in windows {
                    if let Some(app_id) = window["app_id"].as_str() {
                        if !app_id.is_empty() {
                            running.insert(app_id.to_string());
                        }
                    }
                }
            }
            value["running_apps"] = serde_json::json!(running);
            return Ok(value);
        }
        return Ok(serde_json::json!({"event": "ready"}));
    }
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "desktop events require the exact Root-held private GUI endpoint",
    ))
}

#[cfg(not(target_os = "linux"))]
pub(crate) async fn host_desktop_events(
    _params: serde_json::Value,
    _client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    Err(crate::yuosd::protocol::BrokerError::authorization(
        "desktop events require the exact Root-held private GUI endpoint",
    ))
}

#[cfg(not(target_os = "linux"))]
pub(crate) async fn launch(
    _params: serde_json::Value, _client: &crate::yuosd::client_identity::ClientIdentity,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    Err(crate::yuosd::protocol::BrokerError::unavailable("authenticated GUI launch requires Linux"))
}

#[cfg(not(target_os = "linux"))]
pub(crate) use launch as wait;
#[cfg(not(target_os = "linux"))]
pub(crate) use launch as stop;

#[cfg(not(target_os = "linux"))]
pub(crate) async fn request_file_read(
    _params: serde_json::Value, _client: &crate::yuosd::client_identity::ClientIdentity,
    _authority: &crate::yuosd::authority::Decision,
) -> Result<serde_json::Value, crate::yuosd::protocol::BrokerError> {
    Err(crate::yuosd::protocol::BrokerError::unavailable("selected native file read requires Linux"))
}

#[cfg(not(target_os = "linux"))]
pub(crate) use request_file_read as file_read_status;
#[cfg(not(target_os = "linux"))]
pub(crate) use request_file_read as request_file_write;
#[cfg(not(target_os = "linux"))]
pub(crate) use request_file_read as file_write_status;
#[cfg(not(target_os = "linux"))]
pub(crate) use request_file_read as reserve_file_save;
#[cfg(not(target_os = "linux"))]
pub(crate) use request_file_read as request_file_create;
#[cfg(not(target_os = "linux"))]
pub(crate) use request_file_read as file_create_status;
#[cfg(not(target_os = "linux"))]
pub(crate) use request_file_read as reserve_file_create;

#[cfg(not(target_os = "linux"))]
pub(crate) fn validate_optional_mounts(
    _app: &crate::apps::App, _entry: Option<&str>, _home: &std::path::Path, caps: &crate::caps::CapSet,
) -> Result<(), String> {
    crate::worker::derive::granted_path_mounts(caps).map(|_| ())
}
