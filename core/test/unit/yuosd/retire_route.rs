use crate::audit_policy::{OTHER, request_facts};
use crate::yuosd::authority::{Approval, Audience, SubjectSource, TransientCaps};
use crate::yuosd::routes::{Access, Command, Deadline, Kind};
use serde_json::json;

const NAME: &str = "system.component.retire";

#[test]
fn retire_route_requires_direct_peer() {
    let cmd = Command::parse(NAME).expect("component retirement route");
    let route = cmd.route();
    assert_eq!(route.kind, Kind::Mutation);
    assert_eq!(route.access, Access::User);
    assert_eq!(route.budget.deadline, Deadline::Uninterruptible);
    assert_eq!(route.authority.subject, SubjectSource::Peer);
    assert_eq!(route.authority.audience, Audience::SystemService);
    assert_eq!(route.authority.approval, Approval::Ineligible);
    assert_eq!(route.authority.transient, TransientCaps::Excluded);
    assert!(super::requires_root_peer(cmd));
}

#[test]
fn retire_route_closed_input_and_audit() {
    let route = Command::parse(NAME).unwrap().route();
    assert_eq!(route.audit_fields.len(), 1);
    for id in ["core", "base", "desktop"] {
        let params = json!({"component": id});
        assert_eq!((route.decode)(params.clone()).unwrap(), params);
        let facts = request_facts(NAME, &params);
        assert_eq!(facts.command, NAME);
        assert_eq!(facts.params, params);
    }
    for bad in [
        json!(null),
        json!(["base"]),
        json!({}),
        json!({"component": "Desktop"}),
        json!({"component": "core", "session": "bad"}),
        json!({"component": "base", "owner_uid": 0}),
        json!({"component": "desktop", "confirmed": true}),
    ] {
        assert!((route.decode)(bad).is_err());
    }
    let params = json!({"component": "private-value", "path": "private-path"});
    let facts = request_facts(NAME, &params);
    assert_eq!(facts.params, json!({"component": OTHER}));
    assert_eq!(facts.params_omitted, 1);
}

#[test]
fn retire_cli_rejects_bad_arguments() {
    for words in [
        "lifecycle",
        "lifecycle retire-component",
        "lifecycle retire-component unknown",
        "lifecycle retire-component Desktop",
        "lifecycle retire-component core extra",
        "lifecycle retire-component base --confirmed",
    ] {
        let args: Vec<_> = words.split_whitespace().map(str::to_owned).collect();
        let err = crate::router::dispatch(&args).unwrap_err();
        assert_eq!(
            err,
            "usage: yu lifecycle retire-component <core|base|desktop>"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn retire_client_refuses_user_socket_before_sending() {
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    use std::time::Duration;

    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("retirement.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let cmd = Command::parse(NAME).unwrap();
    let req = super::Request::build(cmd, json!({"component":"base"}));
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut byte = [0u8; 1];
        stream.read(&mut byte).unwrap()
    });
    let err = super::request_blocking(&socket, req).unwrap_err();
    assert!(!err.may_have_dispatched());
    assert!(err.to_string().contains("root OS broker"));
    assert_eq!(server.join().unwrap(), 0);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn retire_handler_preserves_authorization_denial() {
    use crate::test_env::{TestEnvVarGuard, lock_env};
    use crate::yuosd::client_identity::ClientIdentity;
    use crate::yuosd::protocol::BrokerErrorKind;
    use crate::yuosd::routes::RouteCall;
    use crate::yuosd::state::DaemonState;

    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let _lock = lock_env();
    let dir = tempfile::tempdir().unwrap();
    let _data = TestEnvVarGuard::set("YUOS_DATA_DIR", dir.path().join("data"));
    let _proc = TestEnvVarGuard::set("YUOS_PROC_DATA_DIR", dir.path().join("proc"));
    let state = DaemonState::new().unwrap();
    let route = Command::parse(NAME).unwrap().route();
    for (uid, app, execution) in [
        (None, None, None),
        (Some(1000), Some(true), None),
        (Some(1000), Some(false), None),
        (Some(1000), None, Some(62000)),
    ] {
        let mut client = ClientIdentity::unknown();
        client.uid = uid;
        client.app_official = app;
        client.execution_uid = execution;
        let err = (route.handler)(RouteCall {
            state: &state,
            client: &client,
            params: json!({"component": "base"}),
            authority: None,
        })
        .await
        .unwrap_err();
        assert_eq!(err.kind, BrokerErrorKind::Unauthorized);
        assert_eq!(err.audit_class, Some("authorization_denied"));
        assert!(err.data.is_none());
    }
}
