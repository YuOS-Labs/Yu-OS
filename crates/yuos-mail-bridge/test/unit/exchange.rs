use super::*;
use serde_json::json;

const ACCOUNT: &str = "00000000-0000-4000-8000-000000000001:account1";
const OTHER: &str = "00000000-0000-4000-8000-000000000001:account2";

fn reference(account: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&json!([account, "native-folder", "public@example.invalid"])).unwrap(),
    )
}

fn request(action: &str, account: Option<&str>, args: Value) -> MailRequest {
    serde_json::from_value(json!({
        "action": action,
        "account": account,
        "args": args,
        "deadline_unix_ms": 123456,
    }))
    .unwrap()
}

#[test]
fn mail_package_marker_requires_the_exact_private_protocol() {
    assert!(check_protocol_marker(br#"{"version":2}"#).is_ok());
    for marker in [
        br#"{"version":1}"#.as_slice(),
        br#"{"version":2,"mailbox":true}"#.as_slice(),
        br#"{"version":"2"}"#.as_slice(),
    ] {
        assert!(check_protocol_marker(marker).is_err());
    }
    assert_eq!(mailbox_command("native_message"), Some("read"));
    assert_eq!(mailbox_command("attachment_file"), None);
    assert_eq!(mailbox_command("draft"), None);
}

#[test]
fn native_mail_references_and_draft_confirmation_cannot_cross_accounts() {
    assert!(prepare(&request(
        "read",
        Some(ACCOUNT),
        json!({"id": reference(OTHER)})
    ))
    .is_err());
    let valid = request(
        "draft_send",
        Some(ACCOUNT),
        json!({
            "id": reference(ACCOUNT),
            "sender_account": OTHER,
            "review": format!("sha256:{}", "a".repeat(64)),
            "confirm": true,
        }),
    );
    assert_eq!(prepare(&valid).unwrap(), None);
    let mut false_confirmation = valid.clone();
    false_confirmation
        .args
        .insert("confirm".into(), json!(false));
    assert!(prepare(&false_confirmation).is_err());
    let mut other_profile = valid;
    other_profile.args.insert(
        "sender_account".into(),
        json!("00000000-0000-4000-8000-000000000002:account2"),
    );
    assert!(prepare(&other_profile).is_err());
}

#[test]
fn mailbox_payloads_reject_provider_credentials_and_unbounded_attachment_requests() {
    assert!(prepare(&request("accounts", None, json!({"provider": "gmail"}))).is_err());
    assert!(prepare(&request(
        "send",
        Some(ACCOUNT),
        json!({
            "to": "public@example.invalid",
            "subject": "hello\r\nBcc: other@example.invalid",
            "body": "",
        })
    ))
    .is_err());
    let valid = request(
        "attachment_download",
        Some(ACCOUNT),
        json!({
            "id": reference(ACCOUNT),
            "attachment": "1.2",
            "output": "/tmp/mail-fixture.pdf",
            "max_bytes": MAX_ATTACHMENT,
        }),
    );
    assert_eq!(
        prepare(&valid).unwrap(),
        Some("/tmp/mail-fixture.pdf".to_string())
    );
    let mut too_large = valid;
    too_large
        .args
        .insert("max_bytes".into(), json!(MAX_ATTACHMENT + 1));
    assert!(prepare(&too_large).is_err());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn only_missing_or_stale_mailbox_sockets_trigger_startup() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let path = root.path().join("private-mail.sock");
    let owner = unsafe { libc::geteuid() };
    assert!(connect(&path, owner).await.unwrap().is_none());
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        connect(&path, owner).await.is_err(),
        "a same-UID impostor is not a native Mail host"
    );
    drop(listener);
    assert!(connect(&path, owner).await.unwrap().is_none());
    fs::remove_file(&path).unwrap();
    fs::write(&path, "not a socket").unwrap();
    assert!(connect(&path, owner).await.is_err());
}
