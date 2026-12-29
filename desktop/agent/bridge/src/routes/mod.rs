//! HTTP routes for `yuos-agent-bridge`.
//!
//! Pure `/api/*` JSON+SSE surface — no static file serving. The
//! React SPA was retired in favour of `yuos-agent-ui` (native
//! libcosmic), which talks to these endpoints directly. If a stray
//! browser hits `/`, axum 404s, which is what we want.

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};

use crate::state::AppState;

mod activities;
mod chat;
mod external_agents;
mod models;
mod memory;
mod nearby;
mod workspaces;
mod sessions;
mod system;
mod voice;

/// Voice uploads carry raw audio (e.g. `audio/webm`); a few minutes of speech
/// easily exceeds axum's 2 MiB default body limit, so raise it on this route.
const VOICE_MAX_BYTES: usize = 25 * 1024 * 1024;
const CONTINUITY_IMPORT_MAX_HTTP_BYTES: usize = 512 * 1024;
const CHAT_MAX_HTTP_BYTES: usize = yuos_agent_protocol::MAX_CHAT_REQUEST_BYTES;

pub fn api() -> Router<AppState> {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/external-agents", get(external_agents::agents))
        .route(
            "/external-agents/sessions",
            get(external_agents::list).post(external_agents::create),
        )
        .route(
            "/external-agents/sessions/:id",
            get(external_agents::get)
                .patch(external_agents::update)
                .delete(external_agents::delete),
        )
        .route("/external-agents/sessions/:id/events", get(external_agents::events))
        .route(
            "/external-agents/sessions/:id/prompt",
            post(external_agents::prompt).layer(DefaultBodyLimit::max(CHAT_MAX_HTTP_BYTES)),
        )
        .route(
            "/external-agents/sessions/:id/queue/:prompt_id",
            axum::routing::delete(external_agents::remove_queued),
        )
        .route("/external-agents/sessions/:id/status", get(external_agents::status))
        .route("/external-agents/sessions/:id/cancel", post(external_agents::cancel))
        .route("/external-agents/sessions/:id/permission", post(external_agents::permission))
        .route(
            "/external-agents/sessions/:id/permissions/:request_id",
            get(external_agents::permission_details),
        )
        .route("/external-agents/sessions/:id/model", post(external_agents::model))
        .route("/external-agents/sessions/:id/mode", post(external_agents::mode))
        .route("/nearby",get(nearby::status))
        .route("/nearby/control",post(nearby::control))
        .route("/workspaces",get(workspaces::list))
        .route("/workspaces/control",post(workspaces::control))
        .route("/workspaces/:id",get(workspaces::get))
        .route("/workspaces/:id/read",post(workspaces::read))
        .route("/workspaces/index-source",post(workspaces::index_source))
        .route("/system/:command", post(system::call))
        .route("/memory/inspect", post(memory::inspect))
        .route("/memory/read", post(memory::read))
        .route("/memory/update", post(memory::update))
        .route("/memory/forget", post(memory::forget))
        .route(
            "/chat",
            post(chat::stream_chat).layer(DefaultBodyLimit::max(CHAT_MAX_HTTP_BYTES)),
        )
        .route("/chat/:task_id/stream", post(chat::stream_task))
        .route("/chat/:task_id/queue", get(chat::queue))
        .route(
            "/chat/:task_id/follow-up",
            post(chat::follow_up).layer(DefaultBodyLimit::max(CHAT_MAX_HTTP_BYTES)),
        )
        .route("/chat/:task_id/cancel", post(chat::cancel_chat))
        .route("/chat/:task_id/say", post(chat::say))
        .route(
            "/activities",
            get(activities::list).post(activities::create),
        )
        .route(
            "/activities/:id",
            get(activities::get).patch(activities::update),
        )
        .route(
            "/activities/:id/continuity/export",
            get(activities::continuity::export),
        )
        .route(
            "/activities/continuity/import",
            post(activities::continuity::import)
                .layer(DefaultBodyLimit::max(CONTINUITY_IMPORT_MAX_HTTP_BYTES)),
        )
        .route("/activities/:id/receipts", get(activities::receipts))
        .route(
            "/activities/:id/capability-policy",
            get(activities::capability_policy::get).post(activities::capability_policy::set),
        )
        .route(
            "/activities/:id/capability-policy/enabled",
            post(activities::capability_policy::enabled),
        )
        .route(
            "/activities/:id/execution-limits",
            get(activities::execution_limits::get).post(activities::execution_limits::set),
        )
        .route(
            "/activities/:id/execution-limits/enabled",
            post(activities::execution_limits::enabled),
        )
        .route(
            "/activities/:id/monetary-budget",
            get(activities::monetary_budget::get).post(activities::monetary_budget::set),
        )
        .route(
            "/activities/:id/monetary-budget/enabled",
            post(activities::monetary_budget::enabled),
        )
        .route(
            "/activities/:id/scheduling-priority",
            get(activities::scheduling_priority::get).post(activities::scheduling_priority::set),
        )
        .route(
            "/activities/:id/object-state",
            get(activities::object_state_list).post(activities::object_state_record),
        )
        .route(
            "/activities/:id/objects",
            get(activities::objects).post(activities::attach_object),
        )
        .route(
            "/activities/:id/operation-preview",
            post(activities::operation_preview),
        )
        .route("/activities/:id/transition", post(activities::transition))
        .route("/activities/:id/run", post(activities::run))
        .route("/activities/:id/work",
            get(activities::automatic_work::get).post(activities::automatic_work::set))
        .route("/activities/:id/work/enabled",post(activities::automatic_work::enabled))
        .route("/tasks/:task_id/retry", post(activities::retry_job))
        .route("/sessions", get(sessions::list).post(sessions::create))
        .route("/sessions/search", get(sessions::search))
        .route("/sessions/changes", get(sessions::changes))
        .route(
            "/sessions/:id",
            get(sessions::get)
                .patch(sessions::update)
                .delete(sessions::delete_one),
        )
        .route("/sessions/:id/history", get(sessions::history))
        .route("/sessions/:id/fork", post(sessions::fork))
        .route("/sessions/:id/revert", post(sessions::revert))
        .route("/models", get(models::list))
        .route(
            "/voice/upload",
            post(voice::upload).layer(DefaultBodyLimit::max(VOICE_MAX_BYTES)),
        )
        .route("/voice/warmup", post(voice::warmup))
}
