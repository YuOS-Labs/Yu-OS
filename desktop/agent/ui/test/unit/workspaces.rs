use super::*;

fn selected_view(revision: u64) -> WorkspaceView {
    WorkspaceView {
        schema: 1,
        workspace: Workspace {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Shared".into(),
            description: String::new(),
            context: String::new(),
            state: WorkspaceState::Active,
            revision,
            access_revision: 1,
            cleanup_pending: false,
            read_links: Vec::new(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        },
        notes: Vec::new(),
        tags: Vec::new(),
        objects: Vec::new(),
        activity_ids: Vec::new(),
    }
}

#[test]
fn offered_paths_are_added_one_confirmation_at_a_time() {
    crate::localize::localize();
    let mut state = Workspaces::default();
    state.offer_share(vec!["/home/a/one".into(), "/home/a/two".into()]);
    state.view = Some(selected_view(1));
    assert_eq!(state.tag_path, "/home/a/one");

    let request = state.update(Message::Tag, true).expect("add request");
    match request.action {
        Action::Control(WorkspaceAction::Tag {
            path,
            expected_revision,
            ..
        }) => {
            assert_eq!(path, "/home/a/one");
            assert_eq!(expected_revision, 1);
        }
        other => panic!("unexpected action {other:?}"),
    }
    state.update(
        Message::Fetched(
            request.generation,
            Ok(Box::new(Response::View(selected_view(2)))),
        ),
        true,
    );
    assert_eq!(state.tag_path, "/home/a/two");
    assert!(state.offered, "the next suggestion still needs its own Add");

    let request = state.update(Message::Tag, true).expect("second add request");
    state.update(
        Message::Fetched(
            request.generation,
            Ok(Box::new(Response::View(selected_view(3)))),
        ),
        true,
    );
    assert!(!state.offered && state.pending_share.is_empty());
}

#[test]
fn failed_add_keeps_the_offered_path_and_queue() {
    crate::localize::localize();
    let mut state = Workspaces::default();
    state.offer_share(vec!["/home/a/one".into(), "/home/a/two".into()]);
    state.view = Some(selected_view(1));
    let request = state.update(Message::Tag, true).expect("add request");
    state.update(
        Message::Fetched(request.generation, Err("revision conflict".into())),
        true,
    );
    assert_eq!(state.tag_path, "/home/a/one");
    assert_eq!(state.pending_share, ["/home/a/two"]);
    assert!(state.offered && !state.tagging_offered);
}

#[test]
fn closing_the_center_drops_an_unconfirmed_offer() {
    let mut state = Workspaces::default();
    state.offer_share(vec!["/home/a/one".into(), "/home/a/two".into()]);
    state.update(Message::Close, true);
    assert!(!state.offered && state.pending_share.is_empty());
}
