//! Write-only EventKit-style OS service for adding local calendar events and tasks.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::agent::tools::mcp::protocol::CallToolResult;
use crate::approvals::{self, app_policy};
use crate::caps::{AppPermission, Cap, Scope, Verb};
use crate::provenance::runtime::PackageRef;

use super::app_sessions::{installed_app, live_app_instance, verify_vendor_app};
use super::authority::Decision;
use super::protocol::BrokerError;
use super::state::DaemonState;
use super::wire::requests::{CalendarWrite, CalendarWriteKind};

const PROVIDER_APP: &str = "calendar";
const CREATE_EVENT_TOOL: &str = "calendar.create";
const CREATE_TASK_TOOL: &str = "calendar.task_create";

pub(super) async fn write(
    state: &DaemonState,
    authority: &Decision,
    params: Value,
) -> Result<Value, BrokerError> {
    let request: CalendarWrite = serde_json::from_value(params)
        .map_err(|_| BrokerError::execution("Invalid Calendar write request"))?;
    let uid = authority.owner_uid();
    if uid == 0 {
        return Err(BrokerError::authorization(
            "Calendar writes require a non-root owner",
        ));
    }
    let caller_id = authority
        .app_id()
        .ok_or_else(|| {
            BrokerError::authorization("Calendar writes require an authenticated App session")
        })?
        .to_string();
    let caller = installed_app(&caller_id)?;
    let caller_package = caller.require_verified()?;
    let host_official = authority.is_official()
        && authority
            .session_id()
            .is_some_and(|s| s.starts_with("host-") || s == "host")
        && authority
            .session()
            .ok()
            .and_then(|s| super::authority::detect_host_official_app_id(s.pid))
            .as_deref()
            == Some(caller_id.as_str());
    if !host_official {
        let instance =
            live_app_instance(authority, &caller_id).map_err(BrokerError::authorization)?;
        if instance.package.as_ref() != Some(&PackageRef::of(caller_package)) {
            return Err(BrokerError::authorization(
                "The calling App package changed; restart it",
            ));
        }
    }
    super::trust_withdrawal::check_package(uid, caller_package)
        .map_err(BrokerError::authorization)?;

    let write_cap = AppPermission::CalendarWrite.representative_cap();
    let full_cap = Cap::new(Verb::DATA_DB_WRITE, Scope::name("calendar"));
    let _authorized = authority
        .require(write_cap.clone())
        .or_else(|_| authority.require(full_cap))
        .map_err(BrokerError::authorization)?;

    let builtin = verify_vendor_app(caller_package, &crate::provenance::trust_store()).is_ok()
        && super::preinstalled::approved(caller_package);
    let declared_full = caller.manifest.permissions.contains(&AppPermission::Calendar);
    let declared_write = caller
        .manifest
        .permissions
        .contains(&AppPermission::CalendarWrite);
    if !builtin && !declared_write && !declared_full {
        return Err(BrokerError::authorization(format!(
            "App `{caller_id}` did not declare `calendar-write` or `calendar` permission"
        )));
    }
    let write_state = app_policy::effective_coarse_state(uid, &caller_id, AppPermission::CalendarWrite)
        .map_err(BrokerError::authorization)?;
    let full_state = app_policy::effective_coarse_state(uid, &caller_id, AppPermission::Calendar)
        .map_err(BrokerError::authorization)?;
    if write_state == app_policy::CoarsePermissionState::Revoked
        || (declared_full && full_state == app_policy::CoarsePermissionState::Revoked)
    {
        return Err(BrokerError::authorization(format!(
            "Calendar access is disabled for `{caller_id}`"
        )));
    }
    if !builtin && !write_state.is_enabled() && !(declared_full && full_state.is_enabled()) {
        let perm = if declared_write {
            AppPermission::CalendarWrite
        } else {
            AppPermission::Calendar
        };
        let prompt_session = app_policy::coarse_prompt_session(uid, &caller_id, perm);
        let rep = perm.representative_cap();
        if approvals::has_approved_grant_for_owner(&prompt_session, &rep, Some(uid))
            .unwrap_or(false)
        {
            let _ = approvals::consume_app_grant_set_once_for_owner(
                &prompt_session,
                std::slice::from_ref(&rep),
                &[],
                Some(uid),
            );
            let _ = app_policy::set_coarse_permission(uid, &caller_id, perm, true);
        } else {
            let caller_name = {
                let raw = caller.manifest.name.current().trim();
                if raw.is_empty() {
                    caller_id.clone()
                } else {
                    raw.to_string()
                }
            };
            let existing = approvals::list_pending_for_owner(Some(uid))
                .into_iter()
                .find(|req| {
                    req.session == prompt_session
                        && req.verb == rep.verb.as_str()
                        && req.scope == rep.scope
                });
            let approval_id = match existing {
                Some(req) => req.id,
                None => approvals::submit_owned(
                    rep.verb,
                    rep.scope,
                    prompt_session,
                    format!(
                        "{caller_name} would like to access {} ({}).",
                        perm.label(),
                        perm.description()
                    ),
                    Some(format!("{caller_name} · Calendar")),
                    Some(uid),
                )
                .map_err(BrokerError::unavailable)?,
            };
            return Err(BrokerError::authorization_required(
                format!("App `{caller_id}` requires `{}` permission", perm.as_str()),
                json!({
                    "status": "approval_required",
                    "approval_id": approval_id,
                    "permission": perm.as_str(),
                }),
            ));
        }
    }

    let (tool, supplied) = build_target_arguments(&request)?;
    let target = installed_app(PROVIDER_APP).map_err(BrokerError::unavailable)?;
    verify_vendor_app(target.require_verified()?, &crate::provenance::trust_store())
        .map_err(BrokerError::authorization)?;
    let prepared = super::app_sessions::prepare_calendar_write(
        &target, &tool, &supplied, uid, &caller_id, authority,
    )?;
    let manager = state
        .app_service_manager()
        .ok_or_else(|| BrokerError::unavailable("Calendar's App service is unavailable"))?;
    let result = manager.call(prepared).await?;
    project_write_receipt(request.kind, result)
}

fn build_target_arguments(
    request: &CalendarWrite,
) -> Result<(&'static str, BTreeMap<String, Value>), BrokerError> {
    let title = request.title.as_str().trim();
    if title.is_empty() {
        return Err(BrokerError::execution("Calendar item title must not be empty"));
    }
    match request.kind {
        CalendarWriteKind::Event => {
            let start = request
                .start
                .as_ref()
                .map(|s| s.as_str().trim())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| BrokerError::execution("Calendar event `start` is required"))?;
            let mut args = BTreeMap::from([
                ("provider".into(), json!("local")),
                ("title".into(), json!(title)),
                ("start".into(), json!(start)),
            ]);
            if let Some(end) = request.end.as_ref().map(|s| s.as_str().trim()).filter(|s| !s.is_empty()) {
                args.insert("end".into(), json!(end));
            }
            if let Some(desc) = request.description.as_ref() {
                args.insert("description".into(), json!(desc.as_str()));
            }
            if let Some(loc) = request.location.as_ref() {
                args.insert("location".into(), json!(loc.as_str()));
            }
            Ok((CREATE_EVENT_TOOL, args))
        }
        CalendarWriteKind::Task => {
            let mut args = BTreeMap::from([("title".into(), json!(title))]);
            if let Some(notes) = request.description.as_ref() {
                args.insert("notes".into(), json!(notes.as_str()));
            }
            if let Some(due) = request.due.as_ref().map(|s| s.as_str().trim()).filter(|s| !s.is_empty()) {
                args.insert("due".into(), json!(due));
            }
            if let Some(priority) = request.priority {
                args.insert("priority".into(), json!(priority.as_str()));
            }
            if let Some(today) = request.today {
                args.insert("today".into(), json!(today));
            }
            if let Some(tags) = request.tags.as_ref().map(|s| s.as_str().trim()).filter(|s| !s.is_empty()) {
                args.insert("tags".into(), json!(tags));
            }
            Ok((CREATE_TASK_TOOL, args))
        }
    }
}

fn project_write_receipt(kind: CalendarWriteKind, result: CallToolResult) -> Result<Value, BrokerError> {
    if result.is_error == Some(true) {
        let message = result
            .structured_content
            .as_ref()
            .and_then(|v| v.get("error"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                result.content.iter().find_map(|item| match item {
                    crate::agent::tools::mcp::protocol::ContentItem::Text { text } => {
                        Some(text.clone())
                    }
                    _ => None,
                })
            })
            .unwrap_or_else(|| "Calendar rejected the write request".into());
        return Err(BrokerError::execution(message));
    }
    let body = result.structured_content.as_ref().ok_or_else(|| {
        BrokerError::indeterminate("Calendar returned no structured write receipt")
    })?;
    let (kind_label, item) = match kind {
        CalendarWriteKind::Event => ("event", body.get("event")),
        CalendarWriteKind::Task => ("task", body.get("task")),
    };
    let item = item.ok_or_else(|| {
        BrokerError::indeterminate("Calendar returned no created item metadata")
    })?;
    let id = item
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| BrokerError::indeterminate("Calendar returned no created item id"))?;
    Ok(json!({
        "created": true,
        "kind": kind_label,
        "id": id,
        "title": item.get("title").and_then(Value::as_str).unwrap_or_default(),
        "object": item.get("object").cloned().unwrap_or(Value::Null),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_and_task_writes_target_local_calendar_and_project_minimal_receipts() {
        let ev_req: CalendarWrite = serde_json::from_value(json!({
            "session": "app-test",
            "kind": "event",
            "title": "Design review",
            "start": "2026-12-15T10:00:00Z",
            "end": "2026-12-15T10:30:00Z",
            "location": "Room A"
        }))
        .unwrap();
        let (tool, args) = build_target_arguments(&ev_req).unwrap();
        assert_eq!(tool, CREATE_EVENT_TOOL);
        assert_eq!(args["provider"], json!("local"));
        assert_eq!(args["title"], json!("Design review"));

        let task_req: CalendarWrite = serde_json::from_value(json!({
            "session": "app-test",
            "kind": "task",
            "title": "Ship SDK",
            "description": "Python + Rust + Node",
            "priority": "high",
            "today": true
        }))
        .unwrap();
        let (task_tool, task_args) = build_target_arguments(&task_req).unwrap();
        assert_eq!(task_tool, CREATE_TASK_TOOL);
        assert_eq!(task_args["notes"], json!("Python + Rust + Node"));
        assert_eq!(task_args["priority"], json!("high"));

        let receipt = project_write_receipt(
            CalendarWriteKind::Task,
            CallToolResult {
                content: Vec::new(),
                is_error: None,
                structured_content: Some(json!({
                    "task": {"id": "t-1", "title": "Ship SDK", "object": "yuos://calendar/task/t-1", "secret": "hidden"},
                    "other_tasks": ["hidden"]
                })),
            },
        )
        .unwrap();
        assert_eq!(
            receipt,
            json!({"created": true, "kind": "task", "id": "t-1", "title": "Ship SDK", "object": "yuos://calendar/task/t-1"})
        );
    }

    #[test]
    fn app_call_consent_round_trips_and_declared_app_calls_grant_scoped_invoke() {
        let parsed = app_policy::parse_app_call_prompt_session("app-call:1000:notes:calendar/calendar.list");
        assert_eq!(parsed, Some((1000, "notes", "calendar/calendar.list")));
        assert!(app_policy::parse_app_call_prompt_session("app-call:1000:notes:invalid").is_none());

        let manifest: crate::caps::Manifest = serde_json::from_value(json!({
            "id": "notes",
            "version": "0.1.0",
            "name": {"en": "Notes"},
            "app_calls": ["calendar/calendar.list"]
        }))
        .unwrap();
        let caps = manifest.expand_coarse_caps(std::path::Path::new("/home/ucm"), &[]);
        assert!(caps.covers(&Cap::new(
            Verb::IPC_INVOKE,
            Scope::name("calendar/calendar.list"),
        )));
        assert!(!caps.covers(&Cap::new(
            Verb::IPC_INVOKE,
            Scope::name("calendar/calendar.delete"),
        )));
    }
}
