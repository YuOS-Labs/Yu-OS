use super::*;

const ID: &str = "00000000-0000-4000-8000-000000000001";
const SHARE: &str = "00000000-0000-4000-8000-000000000002";

fn plan(value: Value) -> Result<Plan, String> {
    parse(&value)
}

#[test]
fn reads_map_to_the_shared_requests() {
    assert_eq!(
        plan(json!({"command":"list"})).unwrap(),
        Plan::Request(ManageRequest::List {})
    );
    assert_eq!(
        plan(json!({"command":"show","id":ID})).unwrap(),
        Plan::Request(ManageRequest::Get { id: ID.into() })
    );
}

#[test]
fn every_change_needs_the_revision_the_model_saw() {
    for input in [
        json!({"command":"archive","id":ID}),
        json!({"command":"restore","id":ID}),
        json!({"command":"share","id":ID,"path":"/home/a"}),
        json!({"command":"unshare","id":ID,"share_id":SHARE}),
        json!({"command":"update","id":ID,"name":"x"}),
    ] {
        assert!(plan(input).unwrap_err().contains("expected_revision"));
    }
}

#[test]
fn share_and_archive_build_the_matching_change() {
    let Plan::Request(ManageRequest::Change { change }) =
        plan(json!({"command":"restore","id":ID,"expected_revision":3})).unwrap()
    else {
        panic!("restore is a change");
    };
    assert_eq!(
        change,
        WorkspaceAction::Archive {
            id: ID.into(),
            expected_revision: 3,
            archived: false
        }
    );
    let Plan::Request(ManageRequest::Change { change }) =
        plan(json!({"command":"share","id":ID,"expected_revision":3,"path":"/home/a"})).unwrap()
    else {
        panic!("share is a change");
    };
    assert!(matches!(change, WorkspaceAction::Tag { kind: None, .. }));

    let Plan::Request(ManageRequest::Change { change }) = plan(json!({
        "command": "share_object",
        "id": ID,
        "expected_revision": 3,
        "app_id": "email",
        "object_type": "mail-message",
        "object_id": "m1",
    }))
    .unwrap() else {
        panic!("share_object is a change");
    };
    assert!(matches!(change, WorkspaceAction::AttachObject { .. }));
}

#[test]
fn deletion_and_unknown_commands_are_not_reachable() {
    for command in ["delete", "note", "bind", "link", "owner"] {
        assert!(plan(json!({"command":command,"id":ID}))
            .unwrap_err()
            .contains("unknown command"));
    }
}

#[test]
fn update_changes_only_supplied_fields_and_rejects_a_stale_revision() {
    let current = json!({"workspace":{
        "id":ID,"name":"Trip","description":"old","context":"keep","revision":4
    }});
    let draft = merged(&current, 4, Some("Trip 2".into()), None, None).unwrap();
    assert_eq!(
        (draft.name.as_str(), draft.description.as_str(), draft.context.as_str()),
        ("Trip 2", "old", "keep")
    );
    assert!(merged(&current, 3, Some("x".into()), None, None)
        .unwrap_err()
        .contains("show it again"));
    assert!(plan(json!({"command":"update","id":ID,"expected_revision":4}))
        .unwrap_err()
        .contains("at least one"));
}

#[test]
fn the_exchange_refuses_owner_only_changes_before_leaving_the_worker() {
    let delete = ContextOperation::Manage {
        request: ManageRequest::Change {
            change: WorkspaceAction::Delete {
                id: ID.into(),
                expected_revision: 1,
                confirm: true,
            },
        },
    };
    assert!(delete.validate().unwrap_err().contains("only to the owner"));
    let read = ContextOperation::Manage {
        request: ManageRequest::List {},
    };
    assert!(read.validate().is_ok());
}
