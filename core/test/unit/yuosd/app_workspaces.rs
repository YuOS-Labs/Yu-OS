use super::*;
use crate::yuosd::authority::{
    authority, Audience, AudienceSet, Binding, Issuance, Issuer, Presentation, Principal,
    Requirement, Subject, Uses,
};
use serde_json::json;
use std::time::Duration;

const WORKSPACE: &str = "00000000-0000-4000-8000-000000000001";
const OTHER: &str = "00000000-0000-4000-8000-000000000002";

fn change(value: Value) -> WorkspaceAction {
    serde_json::from_value(value).unwrap()
}

fn request(value: Value) -> AppWorkspaceRequest {
    serde_json::from_value(value).unwrap()
}

fn decision(caps: Vec<Cap>) -> Decision {
    let uid = unsafe { libc::geteuid() };
    let session = format!("workspace-{}", uuid::Uuid::new_v4().simple());
    let (_, view) = authority()
        .issue(Issuance {
            issuer: Issuer::AppSessionAuthority,
            principal: Principal::of_process(uid, std::process::id()).unwrap(),
            binding: Binding::ProcessTree,
            subject: Subject::session(&session).with_app(Some("yuos-workspace".into())),
            audience: AudienceSet::one(Audience::SystemService),
            caps: crate::caps::CapSet::from_caps(caps),
            lifetime: Duration::from_secs(60),
            uses: Uses::Unbounded,
            index_session: true,
        })
        .unwrap();
    Decision::for_test(
        view,
        "system.workspace.control",
        Audience::SystemService,
        Presentation {
            uid,
            pid: std::process::id(),
            start_time_ticks: crate::proc::read_start_time_ticks_pub(std::process::id()),
            audience: Audience::SystemService,
            route: "system.workspace.control",
            session_id: Some(session),
        },
        None,
        &Requirement::RouteDerived,
    )
}

fn create() -> Value {
    json!({
        "operation": "change",
        "change": {"action": "create", "draft": {"name": "Research", "description": "", "context": ""}},
    })
}

#[test]
fn apps_may_create_rename_archive_and_share_only() {
    let draft = json!({"name": "Research", "description": "", "context": ""});
    for allowed in [
        json!({"action": "create", "draft": draft}),
        json!({"action": "update", "id": WORKSPACE, "expected_revision": 1, "draft": draft}),
        json!({"action": "archive", "id": WORKSPACE, "expected_revision": 1, "archived": true}),
        json!({"action": "tag", "id": WORKSPACE, "expected_revision": 1, "path": "/home/u/a"}),
        json!({"action": "untag", "id": WORKSPACE, "expected_revision": 1, "tag_id": OTHER}),
    ] {
        assert!(app_may(&change(allowed.clone())), "{allowed}");
    }
}

#[test]
fn owner_only_changes_are_refused_before_any_authority_is_spent() {
    for refused in [
        json!({"action": "delete", "id": WORKSPACE, "expected_revision": 1, "confirm": true}),
        json!({"action": "forget_note", "id": WORKSPACE, "expected_revision": 1, "note_id": OTHER}),
        json!({"action": "bind_activity", "id": WORKSPACE, "expected_revision": 1, "activity_id": OTHER}),
        json!({"action": "unbind_activity", "id": WORKSPACE, "expected_revision": 1, "activity_id": OTHER}),
        json!({"action": "revoke_link", "id": WORKSPACE, "expected_revision": 1, "link_id": OTHER}),
        json!({
            "action": "put_note", "id": WORKSPACE, "expected_revision": 1,
            "note": {"title": "t", "content": "c"},
        }),
        json!({
            "action": "read_link", "id": WORKSPACE, "expected_revision": 1,
            "source_workspace_id": OTHER, "target": {"kind": "job", "id": OTHER},
            "note_ids": [], "sources": [],
            "expires_at": "2099-01-01T00:00:00Z",
        }),
    ] {
        let result = plan(request(json!({"operation": "change", "change": refused})));
        assert!(result.is_err(), "{refused}");
    }
}

#[test]
fn looking_needs_observe_and_changing_needs_manage_too() {
    let observe = Cap::unscoped(Verb::WORKSPACE_OBSERVE);
    let manage = Cap::unscoped(Verb::WORKSPACE_MANAGE);
    let (_, list) = plan(request(json!({"operation": "list"}))).unwrap();
    assert_eq!(list, vec![observe.clone()]);
    let (_, get) = plan(request(json!({"operation": "get", "id": WORKSPACE}))).unwrap();
    assert_eq!(get, vec![observe.clone()]);
    let (_, changing) = plan(request(create())).unwrap();
    assert_eq!(changing, vec![observe, manage]);
}

#[test]
fn malformed_identifiers_and_changes_are_refused() {
    assert!(plan(request(json!({"operation": "get", "id": "not-a-uuid"}))).is_err());
    assert!(plan(request(json!({
        "operation": "change",
        "change": {"action": "tag", "id": WORKSPACE, "expected_revision": 1, "path": "relative/path"},
    })))
    .is_err());
}

#[test]
fn authority_is_spent_only_for_the_capabilities_actually_held() {
    let observe = Cap::unscoped(Verb::WORKSPACE_OBSERVE);
    let manage = Cap::unscoped(Verb::WORKSPACE_MANAGE);
    let (_, needs) = plan(request(create())).unwrap();

    assert!(
        authorize(&decision(vec![]), &needs).is_err(),
        "no capability"
    );
    assert!(
        authorize(&decision(vec![observe.clone()]), &needs).is_err(),
        "observing is not managing"
    );
    assert!(
        authorize(&decision(vec![manage.clone()]), &needs).is_err(),
        "managing without observing is refused: the response shows the full view"
    );
    assert!(authorize(&decision(vec![observe.clone(), manage]), &needs).is_ok());

    let (_, looking) = plan(request(json!({"operation": "list"}))).unwrap();
    assert!(authorize(&decision(vec![observe]), &looking).is_ok());
}

#[test]
fn the_request_wire_is_closed() {
    let list: AppWorkspaceControl =
        serde_json::from_value(json!({"session": "s", "request": {"operation": "list"}})).unwrap();
    assert!(matches!(list.request, AppWorkspaceRequest::List {}));
    let get: AppWorkspaceControl = serde_json::from_value(
        json!({"session": "s", "request": {"operation": "get", "id": WORKSPACE}}),
    )
    .unwrap();
    assert!(matches!(get.request, AppWorkspaceRequest::Get { .. }));
    for invalid in [
        json!({"session": "s", "request": {"operation": "list", "extra": 1}}),
        json!({"session": "s", "request": {"operation": "delete", "id": WORKSPACE}}),
        json!({"session": "s", "request": {"operation": "change"}}),
        json!({"session": "s", "request": {"operation": "list"}, "owner": 0}),
        json!({"request": {"operation": "list"}}),
    ] {
        assert!(
            serde_json::from_value::<AppWorkspaceControl>(invalid.clone()).is_err(),
            "{invalid}"
        );
    }
}
