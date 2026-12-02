//! Capability-gated controls for the same live, managed native playback UI.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(test)]
use serde_json::json;
use serde_json::Value;

use super::authority::{Authorized, Decision};
use super::client_identity::ClientIdentity;
use super::wire::requests::{MediaPlayerAction, MediaPlayerControl};
use crate::caps::{Cap, Scope, Verb};

pub(crate) mod gui;
#[cfg(test)]
mod mpris;

const MAX_CALL: Duration = Duration::from_secs(5);
const MAX_OUTPUT: usize = 64 * 1024;
const DEFAULT_MEDIA_SCOPE: &str = "yuos-player";

fn required_cap_for(action: MediaPlayerAction, app: &str) -> Cap {
    Cap::new(
        if action == MediaPlayerAction::Status {
            Verb::DESKTOP_MEDIA_OBSERVE
        } else {
            Verb::DESKTOP_MEDIA_CONTROL
        },
        Scope::name(app),
    )
}

#[cfg(test)]
fn required_cap(action: MediaPlayerAction) -> Cap {
    required_cap_for(action, DEFAULT_MEDIA_SCOPE)
}

fn authorize_for(
    authority: &Decision,
    action: MediaPlayerAction,
    owner: u32,
    app: &str,
) -> Result<Authorized, String> {
    if authority.owner_uid() != owner {
        return Err("Media Player owner mismatch".into());
    }
    authority.require(required_cap_for(action, app))
}

#[cfg(test)]
fn authorize(
    authority: &Decision,
    action: MediaPlayerAction,
    owner: u32,
) -> Result<Authorized, String> {
    authorize_for(authority, action, owner, DEFAULT_MEDIA_SCOPE)
}

fn resolve_target_app(
    owner: u32,
    requested_app: Option<&str>,
    authority: &Decision,
) -> String {
    if let Some(app) = requested_app {
        return app.to_string();
    }
    if let Ok(manager) = super::gui::Manager::get() {
        if let Ok(window) = manager.media_window(owner, None) {
            return window.app_id().to_string();
        }
    }
    authority
        .app_id()
        .unwrap_or(DEFAULT_MEDIA_SCOPE)
        .to_string()
}

fn remaining(deadline: u64) -> Result<Duration, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "system clock precedes the Unix epoch")?
        .as_millis();
    let left = u128::from(deadline)
        .checked_sub(now)
        .filter(|left| *left > 0)
        .ok_or("Media Player deadline expired")?;
    Ok(Duration::from_millis(left.min(MAX_CALL.as_millis()) as u64))
}

pub async fn control(
    params: Value,
    client: &ClientIdentity,
    authority: &Decision,
) -> Result<Value, String> {
    let request: MediaPlayerControl = serde_json::from_value(params)
        .map_err(|error| format!("invalid Media Player request: {error}"))?;
    let uid = client.require_uid()?;
    let target_app = resolve_target_app(uid, request.app.as_ref().map(|t| t.as_str()), authority);
    let _authorized = authorize_for(authority, request.action, uid, &target_app)?;
    let timeout = remaining(request.deadline_unix_ms)?;
    if unsafe { libc::geteuid() } != 0 || uid == 0 {
        return Err("Media Player requires root yuosd and a non-root owner session".into());
    }
    if let Ok(window) = super::gui::Manager::get().and_then(|m| m.media_window(uid, Some(&target_app))) {
        let window_app = window.app_id().to_string();
        return window
            .execute(request.action, timeout, || {
                authorize_for(authority, request.action, uid, &window_app).map(|_| ())
            })
            .await;
    }
    if let Some(host) = gui::host_window(uid) {
        return host.execute(request.action, timeout).await;
    }
    Err("no running Media Player GUI".into())
}

pub fn helper(_args: &[String]) -> Result<Value, String> {
    Err("the owner-bus Media Player helper is retired; use the managed playback service".into())
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/media_player.rs"
    ));
}
