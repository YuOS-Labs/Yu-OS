use super::*;
use crate::yuosd::authority::{
    authority, Audience, AudienceSet, Binding, Issuance, Issuer, Presentation, Principal,
    Requirement, Subject, Uses,
};
use std::time::Duration;

fn decision(caps: Vec<Cap>) -> Decision {
    let route = crate::yuosd::routes::Command::PrivateMailExchange.as_str();
    let uid = unsafe { libc::geteuid() };
    let session = format!("mail-{}", uuid::Uuid::new_v4().simple());
    let (_, view) = authority()
        .issue(Issuance {
            issuer: Issuer::AppSessionAuthority,
            principal: Principal::of_process(uid, std::process::id()).unwrap(),
            binding: Binding::ProcessTree,
            subject: Subject::session(session.clone()),
            audience: AudienceSet::one(Audience::SystemService),
            caps: crate::caps::CapSet::from_caps(caps),
            lifetime: Duration::from_secs(60),
            uses: Uses::Budget(1),
            index_session: true,
        })
        .unwrap();
    Decision::for_test(
        view,
        route,
        Audience::SystemService,
        Presentation {
            uid,
            pid: std::process::id(),
            start_time_ticks: crate::proc::read_start_time_ticks_pub(std::process::id()),
            audience: Audience::SystemService,
            route,
            session_id: Some(session),
        },
        None,
        &Requirement::RouteDerived,
    )
}

#[test]
fn mail_attachment_spends_only_an_exact_write() {
    let _lock = crate::test_env::lock_env();
    let root = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let _data = crate::test_env::TestEnvVarGuard::set("YUOS_DATA_DIR", root.path().join("data"));
    let cap = Cap::new(Verb::FS_WRITE, Scope::path("/tmp/mail-fixture.pdf"));
    let wide = decision(vec![Cap::new(Verb::FS_WRITE, Scope::path("/tmp/**"))]);
    assert!(authorize_attachment(&cap, &wide).is_err());
    let allowed = decision(vec![cap.clone()]);
    authorize_attachment(&cap, &allowed).unwrap();
    assert!(authorize_attachment(&cap, &allowed).is_err());
}

#[test]
fn mail_routes_reject_direct_peers_and_caller_identity_fields() {
    use crate::yuosd::{routes::Command, wire::Fault};
    assert!(Command::parse("system.mail.control").is_none());
    let route = Command::PrivateMailExchange.route();
    for uid in [0, 1000] {
        let mut client = ClientIdentity::unknown();
        client.uid = Some(uid);
        assert_eq!(route.authorize(&client), Err(Fault::NotAuthorized));
    }
    let body = json!({"action":"accounts", "args":{}, "deadline_unix_ms":123456});
    assert!((route.decode)(body.clone()).is_ok());
    for field in ["app_id", "session", "owner_uid", "tool", "socket", "profile"] {
        let mut body = body.clone();
        body[field] = json!("claimed");
        assert!((route.decode)(body).is_err(), "{field}");
    }
}
