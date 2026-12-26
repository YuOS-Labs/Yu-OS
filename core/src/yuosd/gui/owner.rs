//! Asks whoever is at the computer to confirm that they are its owner.
//!
//! The system's own prompt takes the sign-in password, so the App that asks never sees it. The
//! prompt names the App as its package does, and the App says what it is for. The answer goes to
//! that App alone and grants nothing.

use serde_json::{json, Value};

use crate::yuosd::app_sessions::installed_app;
use crate::yuosd::protocol::BrokerError;
use crate::yuosd::wire::requests::GuiOwnerConfirm;

pub(super) async fn confirm(params: Value, owner: u32, app_id: &str) -> Result<Value, BrokerError> {
    let request: GuiOwnerConfirm = serde_json::from_value(params)
        .map_err(|_| BrokerError::execution("invalid owner confirmation request"))?;
    // Empty for a program that isn't installed as an App, such as one being developed.
    let name = installed_app(app_id)
        .map(|app| app.manifest.name.current().to_string())
        .unwrap_or_default();
    let status = tokio::process::Command::new("/usr/libexec/yuos-system-settings")
        .args(["confirm-owner", &owner.to_string(), app_id, &name])
        .arg(request.reason.as_str())
        .env_clear()
        .env("LANG", "C.UTF-8")
        .env("PATH", "/usr/sbin:/usr/bin")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status()
        .await;
    match status.ok().and_then(|status| status.code()) {
        Some(0) => Ok(json!({"confirmed": true})),
        Some(3) => Ok(json!({"confirmed": false})),
        _ => Err(BrokerError::unavailable(
            "The sign-in password could not be checked",
        )),
    }
}
