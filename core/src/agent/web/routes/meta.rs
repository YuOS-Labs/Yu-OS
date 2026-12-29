//! `GET /api/meta` — provider / model / version / token-status.

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::agent::web::state::AppState;

pub async fn handler(State(state): State<AppState>) -> Json<Value> {
    // Re-read the agent config every time so a Copilot sign-in / model
    // switch performed against a running daemon is reflected here on
    // the very next request — see the matching note in `chat.rs` for
    // why the startup snapshot in `state.inner.cfg` is not enough.
    let fresh = crate::config::load_user_config().agent.clone();
    let cfg = if fresh.provider.is_empty() && !state.inner.cfg.provider.is_empty() {
        state.inner.cfg.clone()
    } else {
        fresh
    };
    let hostname = crate::sysinfo::hostname();

    Json(json!({
        "provider": cfg.provider,
        "model": cfg.model,
        "version": crate::BUILD_VERSION,
        "features": features(),
        "hostname": hostname,
        "owner_uid": state.inner.owner_uid,
        "started_at": state.inner.started_at_unix,
        "ui": {
            "title": format!("yuos agent — {hostname}"),
            "subtitle": format!("{} · {}", cfg.provider, cfg.model),
        },
    }))
}

fn features() -> Value {
    json!({
        "approval_statement": crate::yuosd::phone_approvals::STATEMENT_VERSION,
        "enrollment_code": crate::yuosd::phone_approvals::ENROLLMENT_CODE_VERSION,
        "file_digest": 1,
    })
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/agent/web/routes/meta.rs"));
}
