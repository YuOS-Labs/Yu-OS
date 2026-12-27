use super::{RollbackOutcome, rollback_busy_error};
use crate::session::RollbackStatus;
use crate::yuosd::protocol::BrokerErrorKind;

#[test]
fn observation_rollback_busy_reply_has_no_entry_details() {
    // An earlier entry may already be complete. Its details, or the name
    // of the package that was refused, do not belong in this reply.
    let mut previous = None;
    for (seq, detail) in [
        (43, "fixture-one: /private/test/first"),
        (986, "fixture-two: /different/test/second"),
    ] {
        let mut entries = [
            RollbackOutcome {
                seq: seq + 1,
                verb: "fs.write",
                status: RollbackStatus::Restored,
                detail: "file restored /private/test/previous".into(),
            },
            RollbackOutcome {
                seq,
                verb: "sys.package",
                status: RollbackStatus::Failed,
                detail: detail.into(),
            },
        ];
        let reply = rollback_busy_error(&entries);
        assert_eq!(reply.kind, BrokerErrorKind::Unavailable);
        assert!(reply.data.is_none());
        assert!(!reply.message.is_empty() && reply.message.is_ascii());
        assert!(!reply.message.contains("nothing was started"));
        for value in ["/", "fixture", "sys.package", "fs.write", "43", "986"] {
            assert!(!reply.message.contains(value));
        }
        if let Some(message) = previous.replace(reply.message.clone()) {
            assert_eq!(message, reply.message);
        }
        entries[0].status = RollbackStatus::Failed;
        let mixed = rollback_busy_error(&entries);
        assert_ne!(mixed.kind, BrokerErrorKind::Unavailable);
        assert!(mixed.data.is_none());
        assert!(!mixed.message.contains('/') && !mixed.message.contains("fixture"));
    }
}

#[test]
fn observation_busy_final_reply_depends_on_handle_restoration() {
    use super::finish_busy_rollback;
    use crate::yuosd::protocol::{BrokerError, RequestId, Response};

    let entries = [
        RollbackOutcome {
            seq: 73,
            verb: "fs.write",
            status: RollbackStatus::Skipped,
            detail: "/private/earlier".into(),
        },
        RollbackOutcome {
            seq: 72,
            verb: "sys.package",
            status: RollbackStatus::Failed,
            detail: "private-package".into(),
        },
    ];
    for pass in [&entries[1..], &entries[..]] {
        let restored = finish_busy_rollback(pass, Ok(()));
        let expected = rollback_busy_error(pass);
        assert_eq!(restored.kind, expected.kind);
        assert_eq!(restored.message, expected.message);
        assert!(restored.data.is_none());
        assert_eq!(
            restored
                .message
                .contains("Request the rollback again shortly"),
            pass.len() == 1
        );

        for mut failure in [
            BrokerError::execution("transaction already active: private-id"),
            BrokerError::unavailable("private lock detail").classified("state.lock"),
        ] {
            let kind = failure.kind;
            let audit = failure.audit_class;
            failure.data = Some(serde_json::json!({"id": "private-id"}));
            let reply = finish_busy_rollback(pass, Err(failure));
            assert_eq!(reply.kind, kind);
            assert_eq!(reply.audit_class, audit);
            let response = Response::handler_error(RequestId::generate(), reply);
            assert_eq!(response.error.as_ref().unwrap().audit_class, audit);
            let wire = serde_json::to_value(response).unwrap();
            assert_eq!(wire["ok"], false);
            assert_eq!(
                wire["error"],
                serde_json::json!({
                    "code": kind.code(),
                    "message": "Transaction rollback is incomplete. The transaction handle could not be restored. Check the transaction status before taking further action."
                })
            );
        }
    }
}
