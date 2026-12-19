use super::*;
use crate::yuosd::routes::Command;

const INVITATION: &str = concat!(
    "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\n",
    "UID:invite-1@example.org\r\n",
    "DTSTART:20270109T130000Z\r\nDTEND:20270109T143000Z\r\n",
    "ORGANIZER;CN=\"Organizer: Team\":mailto:host@example.org\r\n",
    "ATTENDEE;CN=Recipient:mailto:owner@example.org\r\n",
    "SUMMARY:Planning\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
);

fn request(ics: &str, response: Option<&str>) -> CalendarInvitation {
    serde_json::from_value(json!({
        "session": "app-test", "ics": ics, "response": response,
        "source_mailbox": "owner@example.org", "organizer": "host@EXAMPLE.ORG"
    }))
    .unwrap()
}

#[test]
fn calendar_invitation_review_is_bound_to_a_single_event_for_this_mailbox() {
    let invitation = request(INVITATION, Some("accept"));
    let reviewed = preview(&invitation).unwrap();
    assert_eq!(reviewed.action(), "accepted");
    let reason = reviewed.reason(&invitation);
    assert!(reason.contains("host@EXAMPLE.ORG"));
    assert!(reason.contains("owner@example.org"));
    assert!(reason.contains("2027-01-09 · 13:00 – 14:30 UTC"));
    assert!(!reason.contains("SUMMARY"));

    for replacement in [
        INVITATION.replace("mailto:owner@", "mailto:another@"),
        INVITATION.replace("mailto:host@", "mailto:another@"),
        INVITATION.replace("SUMMARY:Planning", "UID:a-second-event"),
        INVITATION.replace("SUMMARY:Planning", "RRULE:FREQ=DAILY"),
    ] {
        assert!(preview(&request(&replacement, Some("accept"))).is_err());
    }
}

#[test]
fn calendar_invitation_cancellation_is_not_an_rsvp() {
    let cancelled = INVITATION.replace("METHOD:REQUEST", "METHOD:CANCEL");
    assert_eq!(
        preview(&request(&cancelled, None)).unwrap().action(),
        "cancelled"
    );
    assert!(preview(&request(&cancelled, Some("decline"))).is_err());
    assert!(preview(&request(INVITATION, None)).is_err());
}

#[test]
fn calendar_invitation_review_digest_changes_with_the_selected_payload_and_packages() {
    let package = |id: &str| PackageRef {
        kind: crate::provenance::PackageKind::App,
        id: id.into(),
        content_digest: "0".repeat(64),
        publisher_key_id: None,
        tier: "vendor".into(),
        developer_path: None,
        system_desktop: None,
    };
    let email = package("yuos-mail");
    let mut calendar = package(PROVIDER_APP);
    let accepted = request(INVITATION, Some("accept"));
    let digest = operation_digest(&email, &calendar, &accepted).unwrap();
    assert_ne!(
        digest,
        operation_digest(&email, &calendar, &request(INVITATION, Some("decline"))).unwrap(),
    );
    let modified = INVITATION.replace("SUMMARY:Planning", "SUMMARY:Different event");
    assert_ne!(
        digest,
        operation_digest(&email, &calendar, &request(&modified, Some("accept"))).unwrap()
    );
    calendar.content_digest = "1".repeat(64);
    assert_ne!(
        digest,
        operation_digest(&email, &calendar, &accepted).unwrap()
    );
}

#[test]
fn calendar_invitation_route_rejects_direct_peers_and_authority_fields() {
    let route = Command::SystemCalendarInvitation.route();
    let mut peer = ClientIdentity::unknown();
    peer.uid = Some(1000);
    peer.pid = Some(200);
    assert!(route.authorize(&peer).is_err());

    let mut wire = serde_json::to_value(request(INVITATION, Some("accept"))).unwrap();
    assert!((route.decode)(wire.clone()).is_ok());
    wire["app_id"] = json!("email");
    assert!((route.decode)(wire).is_err());
}

#[test]
fn calendar_invitation_receipt_does_not_export_other_provider_data() {
    let reviewed = preview(&request(INVITATION, Some("accept"))).unwrap();
    let result = CallToolResult {
        content: Vec::new(),
        is_error: None,
        structured_content: Some(json!({
            "event_id": "evt-invite-0123456789abcdef0123456789abcdef",
            "status": "accepted",
            "private_events": ["do not return"]
        })),
    };
    assert_eq!(
        project_result(&reviewed, result.clone())
            .unwrap()
            .as_object()
            .unwrap()
            .len(),
        3
    );
    let decline = preview(&request(INVITATION, Some("decline"))).unwrap();
    assert!(project_result(&decline, result).is_err());
}

#[test]
fn foreground_broker_tasks_allow_invitation_requests_while_unattended_jobs_do_not() {
    use crate::agent::service::{Job, JobStatus};
    use crate::session::{SessionClient, SessionSource};

    let make = |source: SessionSource| {
        let mut job = Job::new_pending_with_client(
            "respond to invite".into(),
            None,
            None,
            Some("ses-1".into()),
            None,
            Some(1000),
            Some("/home/ucm".into()),
            SessionClient::new(source, false, true),
        );
        job.status = JobStatus::Running;
        job
    };

    let foreground = make(SessionSource::BrokerTask);
    assert!(!foreground.client.attended);
    assert!(job_allows_invitation(&foreground, 1000));
    assert!(!job_allows_invitation(&foreground, 1001));

    for source in [
        SessionSource::ScheduledTrigger,
        SessionSource::DelegatedAgent,
        SessionSource::ExternalMcp,
        SessionSource::System,
        SessionSource::Unknown,
    ] {
        assert!(!job_allows_invitation(&make(source), 1000), "{source:?}");
    }

    let mut delegated = make(SessionSource::BrokerTask);
    delegated.delegated_from_session_id = Some("ses-parent".into());
    assert!(!job_allows_invitation(&delegated, 1000));

    let mut auto_work = make(SessionSource::BrokerTask);
    auto_work.activity_work_generation = Some("gen-1".into());
    assert!(!job_allows_invitation(&auto_work, 1000));

    let mut plan_only = make(SessionSource::BrokerTask);
    plan_only.plan_only = true;
    assert!(!job_allows_invitation(&plan_only, 1000));

    let mut cancelled = make(SessionSource::BrokerTask);
    cancelled.cancel_requested_at = Some("2026-12-11T00:00:00Z".into());
    assert!(!job_allows_invitation(&cancelled, 1000));
}

#[test]
fn calendar_invitation_tcc_permission_persists_allow_and_honors_revocation() {
    use crate::approvals::{self, GrantDuration, app_policy::{self, CoarsePermissionState}};

    let _lock = crate::test_env::lock_env();
    let root = tempfile::tempdir().unwrap();
    let _data = crate::test_env::TestEnvVarGuard::set("YUOS_DATA_DIR", root.path());

    let owner = 1000;
    let perm = AppPermission::CalendarInvitations;
    assert_eq!(
        app_policy::effective_coarse_state(owner, "yuos-mail", perm).unwrap(),
        CoarsePermissionState::AskOnFirstUse
    );

    let cap = permission();
    let prompt_session = app_policy::coarse_prompt_session(owner, "yuos-mail", perm);
    let id = approvals::submit_owned(
        cap.verb,
        cap.scope.clone(),
        &prompt_session,
        "Add and update calendar invitations without reading existing events or sending replies.",
        Some("Email · Calendar".into()),
        Some(owner),
    )
    .unwrap();
    let pending = approvals::lookup_pending(&id).unwrap();
    assert!(approvals::supported_durations(&pending).unwrap().contains(&GrantDuration::Forever));

    approvals::approve_for_owner(&id, GrantDuration::Forever, None, None, Some(owner)).unwrap();
    assert_eq!(
        app_policy::effective_coarse_state(owner, "yuos-mail", perm).unwrap(),
        CoarsePermissionState::Granted
    );

    app_policy::set_coarse_permission(owner, "yuos-mail", perm, false).unwrap();
    assert_eq!(
        app_policy::effective_coarse_state(owner, "yuos-mail", perm).unwrap(),
        CoarsePermissionState::Revoked
    );
}
