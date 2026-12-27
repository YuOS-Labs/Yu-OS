use super::retire_peer;
use crate::extension_host::protocol::HostPurpose;
use crate::yuosd::client_identity::{AuthenticatedExtensionHost, ClientIdentity};
use crate::yuosd::protocol::BrokerErrorKind;

fn native(uid: u32) -> ClientIdentity {
    let mut c = ClientIdentity::unknown();
    c.uid = Some(uid);
    c.pid = Some(41);
    c.gid = Some(123);
    c.start_time_ticks = Some(52);
    c
}

fn denied(c: &ClientIdentity) {
    let err = retire_peer(c).unwrap_err();
    assert_eq!(err.kind, BrokerErrorKind::Unauthorized);
    assert!(err.data.is_none());
    assert!(!err.message.is_empty());
    assert_eq!(
        err.message,
        retire_peer(&ClientIdentity::unknown()).unwrap_err().message
    );
    assert!(!err.message.contains("private"));
}

#[test]
fn retire_peer_native_identity() {
    for uid in [0, 1000, 1001] {
        let mut c = native(uid);
        for attended in [true, false] {
            c.attended_local = attended;
            assert_eq!(retire_peer(&c).unwrap(), uid);
        }
    }
    let mut incomplete = native(1000);
    incomplete.uid = None;
    denied(&incomplete);
    denied(&ClientIdentity::unknown());
}

#[test]
fn retire_peer_denies_app_origin() {
    for uid in [0, 1000] {
        for official in [false, true] {
            let mut c = native(uid);
            c.app_official = Some(official);
            c.attended_local = true;
            denied(&c);
        }
    }
}

#[test]
fn retire_peer_denies_delegation() {
    for purpose in [HostPurpose::Task, HostPurpose::AppService] {
        let host = AuthenticatedExtensionHost {
            purpose,
            lease_id: "private-lease".into(),
            authority_session_id: None,
            host_session_id: None,
            owner_uid: 1000,
            extension_uid: 62000,
            capability_generation: "private-generation".into(),
            host_pid: 41,
            host_start_time_ticks: Some(52),
            task_session: None,
        };
        let mut c = ClientIdentity::from_verified_delegation(41, 1000, 62000, 123, 52, host);
        denied(&c);
        c.execution_uid = None;
        denied(&c);
        c.extension_host = None;
        for execution_uid in [1000, 62000] {
            c.execution_uid = Some(execution_uid);
            denied(&c);
        }
    }
}
