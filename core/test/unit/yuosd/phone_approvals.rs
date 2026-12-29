use super::*;

const ID: &str = "ph-00112233445566778899aabbccddeeff";
const NAME: &str = "Test phone";

/// Encoding fixture only: these bytes are not a point on the curve.
fn synthetic_point() -> [u8; 65] {
    let mut point = [0x11; 65];
    point[0] = 4;
    point[33..].fill(0x22);
    point
}

/// The only place that knows how `match_code` is called.
fn enrollment_code(id: &str, point: &[u8], method: Method, name: &str) -> String {
    match_code(id, point, method, name)
}

fn sample_code() -> String {
    enrollment_code(ID, &synthetic_point(), Method::Face, NAME)
}

fn enroll_body() -> Value {
    json!({
        "name": NAME,
        "public_key": URL_SAFE_NO_PAD.encode(synthetic_point()),
        "method": "face",
    })
}

#[test]
fn unlock_methods_use_the_names_covered_by_the_code() {
    for (method, name) in [
        (Method::Face, "face"),
        (Method::Fingerprint, "fingerprint"),
        (Method::Passcode, "passcode"),
    ] {
        assert_eq!(serde_json::to_value(method).unwrap(), json!(name));
        assert_eq!(
            serde_json::from_value::<Method>(json!(name)).unwrap(),
            method
        );
    }
    for unknown in ["Face", "pin", ""] {
        assert!(serde_json::from_value::<Method>(json!(unknown)).is_err());
    }
}

#[test]
fn code_changes_with_the_public_key() {
    let mut point = synthetic_point();
    point[64] ^= 1;
    assert_eq!(sample_code(), sample_code());
    assert_ne!(
        enrollment_code(ID, &point, Method::Face, NAME),
        sample_code()
    );
}

#[test]
fn code_changes_with_the_enrollment_id() {
    assert_ne!(
        enrollment_code(
            "ph-00112233445566778899aabbccddeefe",
            &synthetic_point(),
            Method::Face,
            NAME
        ),
        sample_code()
    );
}

#[test]
fn code_changes_with_the_unlock_method() {
    let code = |method| enrollment_code(ID, &synthetic_point(), method, NAME);
    assert_ne!(code(Method::Face), code(Method::Fingerprint));
    assert_ne!(code(Method::Face), code(Method::Passcode));
    assert_ne!(code(Method::Fingerprint), code(Method::Passcode));
}

#[test]
fn code_changes_with_the_phone_name() {
    assert_ne!(
        enrollment_code(ID, &synthetic_point(), Method::Face, "Test phonf"),
        sample_code()
    );
}

#[test]
fn code_matches_the_face_vector() {
    assert_eq!(sample_code(), "WY2A-ZBYD-FIU6-ONCC");
}

#[test]
fn code_matches_the_passcode_vector() {
    assert_eq!(
        enrollment_code(ID, &synthetic_point(), Method::Passcode, NAME),
        "MGND-LDT6-PXDE-PWTV"
    );
}

#[test]
fn code_is_shown_as_four_groups_of_four() {
    let code = sample_code();
    let groups: Vec<&str> = code.split('-').collect();
    assert_eq!(groups.len(), 4, "unexpected groups in {code}");
    for group in groups {
        assert_eq!(group.len(), 4, "unexpected group length in {code}");
        assert!(
            group
                .bytes()
                .all(|byte| matches!(byte, b'A'..=b'Z' | b'2'..=b'7')),
            "unexpected character in {code}"
        );
    }
}

#[test]
fn enrollment_accepts_code_version_2() {
    let mut request = enroll_body();
    request["code_version"] = json!(2);
    let body = serde_json::from_value::<body::PhoneApprovalEnroll>(request.clone())
        .expect("a version 2 enrollment must be accepted");
    assert_eq!(serde_json::to_value(body).unwrap(), request);
}

#[test]
fn enrollment_rejects_a_missing_code_version() {
    assert!(
        serde_json::from_value::<body::PhoneApprovalEnroll>(enroll_body()).is_err(),
        "an enrollment without code_version must be rejected"
    );
}

fn request_v2() -> Value {
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
    let rng = ring::rand::SystemRandom::new();
    let algorithm = &ECDSA_P256_SHA256_ASN1_SIGNING;
    let bytes = EcdsaKeyPair::generate_pkcs8(algorithm, &rng).unwrap();
    let key = EcdsaKeyPair::from_pkcs8(algorithm, bytes.as_ref(), &rng).unwrap();
    json!({
        "name": NAME,
        "public_key": URL_SAFE_NO_PAD.encode(key.public_key().as_ref()),
        "method": "fingerprint",
        "code_version": 2,
    })
}

fn prepare(request: Value) -> Result<(Enrollment, Value), String> {
    prepare_enrollment(serde_json::from_value(request).map_err(|e| e.to_string())?)
}

#[test]
fn enrollment_checks_version_and_exact_method_before_update() {
    let mut request = request_v2();
    request["code_version"] = json!(1);
    assert!(prepare(request.clone()).is_err());
    request["code_version"] = json!(2);
    for method in ["pin", " face", "face "] {
        request["method"] = json!(method);
        assert!(prepare(request.clone()).is_err());
    }
}

#[test]
fn enrollment_preserves_exact_utf8_name_within_byte_limit() {
    let mut request = request_v2();
    for name in ["x".to_string(), "é".repeat(64)] {
        request["name"] = json!(name);
        assert_eq!(prepare(request.clone()).unwrap().0.phone.name, name);
    }
    let too_long = format!("{}x", "é".repeat(64));
    for name in ["", " ", " x", "x\u{3000}", "\nx", &too_long] {
        request["name"] = json!(name);
        assert!(prepare(request.clone()).is_err());
    }
}

#[test]
fn enrollment_rejects_bad_points_and_noncanonical_base64url() {
    let mut request = request_v2();
    let key = request["public_key"].as_str().unwrap();
    let mut point = URL_SAFE_NO_PAD.decode(key).unwrap();
    let mut bad_keys = vec![
        format!("{key}="),
        format!(" {key}"),
        URL_SAFE_NO_PAD.encode(&point[..64]),
    ];
    point[0] = 3;
    bad_keys.push(URL_SAFE_NO_PAD.encode(point));
    for bad in bad_keys {
        request["public_key"] = json!(bad);
        assert!(prepare(request.clone()).is_err());
    }
}

#[test]
fn enrollment_reply_contains_only_id_and_five_minute_deadline() {
    let (mut enrollment, reply) = prepare(request_v2()).unwrap();
    let id = &enrollment.phone.id;
    assert_eq!(id.len(), 35);
    assert!(id
        .strip_prefix("ph-")
        .unwrap()
        .bytes()
        .all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        reply,
        json!({"id": id, "expires_at": enrollment.phone.added_at + 300})
    );
    assert_eq!(status(&enrollment), ReviewStatus::Pending);
    enrollment.phone.added_at = now() - 300;
    assert_eq!(status(&enrollment), ReviewStatus::Expired);
}

#[test]
#[ignore = "F-3 negotiate desktop bridge protocol 6 from Core"]
fn f3_core_external_agents_use_bridge_version_six() {
    assert_eq!(external_agents::PROTOCOL_VERSION, "6");
}

fn f3_core_decision(id: &str, revision: u64) -> Decision {
    Decision::Review(ReviewDecision {
        id: id.into(),
        revision,
        action: ReviewAction::ApplyChoices,
        choices: vec![PermissionSelection {
            permission_id: id.into(),
            choice: PermissionChoice::AllowOnce,
        }],
    })
}

fn f3_core_issue_bytes(size: usize) {
    let phone = prepare(request_v2()).unwrap().0.phone;
    let id = random_id();
    let mut statement = json!({
        "purpose":"yuos-phone-approval-v2", "id":"ap-17", "challenge":id, "phone":phone.id,
        "revision":"9007199254740993", "reason":"核对\n\"report\" >>>???", "description":""
    });
    statement["description"] = json!("x".repeat(size - serde_json::to_vec(&statement).unwrap().len()));
    let raw = serde_json::to_vec(&statement).unwrap();
    assert_eq!(raw.len(), size);
    let decision = f3_core_decision("ap-17", 9_007_199_254_740_993);
    let result = issue(42_103, phone, decision, id.clone(), statement);
    // Remove only this fixture's entry, even when an oversized issue unexpectedly succeeded.
    let stored = CHALLENGES.lock().unwrap().remove(&id);
    if size > 65_536 {
        assert!(result.is_err() && stored.is_none(), "issued an oversized statement");
        return;
    }
    let reply = result.unwrap();
    assert_eq!(reply["challenge"], id);
    let encoded = reply["statement"].as_str().unwrap();
    // The runs of '>' and '?' exercise both URL-specific alphabet entries.
    assert!(encoded.contains('-') && encoded.contains('_') && !encoded.contains('='));
    assert!(URL_SAFE_NO_PAD.decode(encoded).unwrap() == raw);
    assert!(stored.unwrap().statement == raw);
}

#[test]
fn f3_core_issue_preserves_raw_utf8_through_64_kib_inclusive() {
    f3_core_issue_bytes(65_535);
    f3_core_issue_bytes(65_536);
}

#[test]
#[ignore = "F-3 refuse statements larger than 64 KiB before storing a challenge"]
fn f3_core_issue_rejects_one_byte_over_limit() {
    f3_core_issue_bytes(65_537);
}

async fn f3_core_signed_approval(v2: bool) {
    use crate::caps::{Scope, Verb};
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if std::env::var("YUOS_F3_CORE_SIGN").as_deref() != Ok(name) {
        let dir = tempfile::tempdir().unwrap();
        let mut child = tokio::process::Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", name, "--include-ignored", "--test-threads=1"])
            .current_dir(dir.path()).env_clear()
            .env("YUOS_F3_CORE_SIGN", name)
            .env("HOME", dir.path())
            .env("YUOS_DATA_DIR", dir.path().join("data"))
            .env("YUOS_CAPS_DATA_DIR", dir.path().join("caps"))
            .env("YUOSD_SOCKET", dir.path().join("unbound.sock"))
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(10), child.output()).await.unwrap().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && stdout.contains("1 passed;"),
            "{stdout}{}", String::from_utf8_lossy(&output.stderr));
        return;
    }
    let dir = std::env::current_dir().unwrap();
    assert!(dir.starts_with(std::env::temp_dir()));
    assert_eq!(crate::paths::data_dir(), dir.join("data"));
    assert_eq!(crate::paths::caps_data_dir(), dir.join("caps"));
    assert_eq!(crate::yuosd::config::socket_path(), dir.join("unbound.sock"));
    let owner = 42_104;
    let client = ClientIdentity { uid: Some(owner), ..ClientIdentity::unknown() };
    let rng = ring::rand::SystemRandom::new();
    let alg = &ECDSA_P256_SHA256_ASN1_SIGNING;
    let bytes = EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
    let key = EcdsaKeyPair::from_pkcs8(alg, bytes.as_ref(), &rng).unwrap();
    let mut body = enroll_body();
    body["code_version"] = json!(2);
    body["public_key"] = json!(URL_SAFE_NO_PAD.encode(key.public_key().as_ref()));
    let phone = prepare(body).unwrap().0.phone;
    update(owner, |store| { store.phones.push(phone.clone()); Ok(()) }).unwrap();
    let id = crate::approvals::submit_owned(Verb::SYS_OBSERVE, Scope::name("hardware"),
        "session-f3", "Review\n清单", None, Some(owner)).unwrap();
    let review = presentation::get(owner, &id).unwrap();
    let reply = if v2 {
        let params = json!({"phone":phone.id, "id":id, "revision":review.revision,
                            "statement_version":2, "choice":"allow_once"});
        challenge(params, &client).await.expect("issue the v2 capability statement")
    } else {
        let nonce = random_id();
        let statement = json!({"challenge":nonce, "id":id, "reason":"Review\n清单"});
        issue(owner, phone.clone(), f3_core_decision(&id, review.revision), nonce, statement).unwrap()
    };
    let nonce = reply["challenge"].as_str().unwrap();
    assert!(nonce.len() == 32 && nonce.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let encoded = reply["statement"].as_str().unwrap();
    let raw = URL_SAFE_NO_PAD.decode(encoded).unwrap();
    if v2 {
        let statement: Value = serde_json::from_slice(&raw).unwrap();
        let display = serde_json::to_value(review.capability_display().unwrap().unwrap()).unwrap();
        for (field, value) in display.as_object().unwrap() {
            assert_eq!(statement.get(field), Some(value), "{field}");
        }
        assert_eq!(statement["purpose"], "yuos-phone-approval-v2");
        assert_eq!(statement["phone"], phone.id);
        assert_eq!(statement["challenge"], reply["challenge"]);
        assert_eq!(statement["choice"], "allow_once");
        assert!(statement["computer"].is_string());
        assert_eq!(statement["expires_at"].as_u64().unwrap(), statement["issued_at"].as_u64().unwrap() + 60);
    }
    let signature = URL_SAFE_NO_PAD.encode(key.sign(&rng, &raw).unwrap().as_ref());
    assert!(verify(&phone.public_key, encoded.as_bytes(), &signature).is_err());
    assert!(verify(&phone.public_key, &raw, &format!("{signature}=")).is_err());
    let submission = json!({"challenge":nonce, "signature":signature});
    let accepted = sign(submission.clone(), &client).await.unwrap();
    assert_eq!(accepted, json!({"id":id, "status":"completed"}));
    assert!(!CHALLENGES.lock().unwrap().contains_key(nonce));
    let replay = sign(submission, &client).await.unwrap_err();
    if v2 {
        assert_eq!(replay.data.unwrap()["code"], "approval_expired");
    }
}

#[tokio::test]
async fn f3_core_sign_consumes_one_raw_statement_only_once() {
    f3_core_signed_approval(false).await;
}

#[tokio::test]
#[ignore = "F-3 issue the complete capability display and classify repeated signatures as expired"]
async fn f3_core_v2_capability_display_and_replay_code() {
    f3_core_signed_approval(true).await;
}
