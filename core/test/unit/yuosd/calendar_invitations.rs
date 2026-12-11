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
    assert!(reason.contains("invite-1@example.org"));
    assert!(reason.contains("2027-01-09 13:00:00 UTC"));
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
    let email = package(SOURCE_APP);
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
