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
    let result = issue(42_103, phone, decision, id.clone(), statement, Issued::now());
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
fn f3_core_issue_rejects_one_byte_over_limit() {
    f3_core_issue_bytes(65_537);
}

/// Runs the calling test again in a child process that has its own storage, and
/// returns that process's directory there. `None` once the child has passed.
async fn f3_core_isolated() -> Option<PathBuf> {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if std::env::var("YUOS_F3_CORE_SIGN").as_deref() != Ok(name) {
        let dir = tempfile::tempdir().unwrap();
        let mut child = tokio::process::Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", name, "--include-ignored", "--test-threads=1"])
            .current_dir(dir.path()).env_clear()
            .env("TMPDIR", std::env::temp_dir())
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
        return None;
    }
    let dir = std::env::current_dir().unwrap();
    assert!(dir.starts_with(std::env::temp_dir()));
    assert_eq!(crate::paths::data_dir(), dir.join("data"));
    assert_eq!(crate::paths::caps_data_dir(), dir.join("caps"));
    assert_eq!(crate::yuosd::config::socket_path(), dir.join("unbound.sock"));
    Some(dir)
}

async fn f3_core_signed_approval(v2: bool) {
    use crate::caps::{Scope, Verb};
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

    if f3_core_isolated().await.is_none() {
        return;
    }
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
        issue(owner, phone.clone(), f3_core_decision(&id, review.revision), nonce, statement, Issued::now()).unwrap()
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
async fn f3_core_v2_capability_display_and_replay_code() {
    f3_core_signed_approval(true).await;
}

/// An enrolled phone with its key, and the owner it belongs to.
struct F3Phone {
    owner: u32,
    client: ClientIdentity,
    phone: Phone,
    key: ring::signature::EcdsaKeyPair,
}

impl F3Phone {
    fn enroll(owner: u32, method: Method) -> Self {
        use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING as ALG};
        let rng = ring::rand::SystemRandom::new();
        let bytes = EcdsaKeyPair::generate_pkcs8(&ALG, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ALG, bytes.as_ref(), &rng).unwrap();
        let mut phone = prepare(request_v2()).unwrap().0.phone;
        phone.method = method;
        phone.public_key = URL_SAFE_NO_PAD.encode(key.public_key().as_ref());
        update(owner, |store| { store.phones.push(phone.clone()); Ok(()) }).unwrap();
        let client = ClientIdentity { uid: Some(owner), ..ClientIdentity::unknown() };
        Self { owner, client, phone, key }
    }

    /// An unanswered request and the revision its card shows.
    fn request(&self, reason: &str) -> (String, u64) {
        use crate::caps::{Scope, Verb};
        let id = crate::approvals::submit_owned(Verb::SYS_OBSERVE, Scope::name("hardware"),
            "session-f3", reason, None, Some(self.owner)).unwrap();
        let revision = presentation::get(self.owner, &id).unwrap().revision;
        (id, revision)
    }

    async fn ask(&self, id: &str, revision: u64, choice: &str) -> Result<Value, BrokerError> {
        challenge(json!({"phone":self.phone.id, "id":id, "revision":revision,
                         "statement_version":2, "choice":choice}), &self.client).await
    }

    async fn ask_agent(&self, digest: &Value) -> Result<Value, BrokerError> {
        challenge_agent(json!({"phone":self.phone.id, "session":external_agents::tests::SESSION,
            "request":"9f2c", "statement_version":2, "operation_sha256":digest}), &self.client).await
    }

    fn signature(&self, reply: &Value) -> Value {
        let raw = URL_SAFE_NO_PAD.decode(reply["statement"].as_str().unwrap()).unwrap();
        let signature = self.key.sign(&ring::rand::SystemRandom::new(), &raw).unwrap();
        json!({"challenge":reply["challenge"], "signature":URL_SAFE_NO_PAD.encode(signature.as_ref())})
    }

    async fn sign(&self, reply: &Value) -> Result<Value, BrokerError> {
        sign(self.signature(reply), &self.client).await
    }

    fn granted(&self) -> bool {
        use crate::caps::{Cap, Scope, Verb};
        crate::approvals::has_approved_grant_for_owner("session-f3",
            &Cap::new(Verb::SYS_OBSERVE, Scope::name("hardware")), Some(self.owner)).unwrap()
    }
}

fn f3_core_statement(reply: &Value) -> Value {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(reply["statement"].as_str().unwrap()).unwrap()).unwrap()
}

/// The code of a refusal, checked to be the only thing sent beside its text.
#[track_caller]
fn f3_core_code(result: Result<Value, BrokerError>) -> String {
    let error = result.unwrap_err();
    let data = error.data.unwrap_or_else(|| panic!("no code: {}", error.message));
    let code = data["code"].as_str().unwrap().to_string();
    assert_eq!(data, json!({"code":code}));
    code
}

fn f3_core_no_challenges() -> bool {
    CHALLENGES.lock().unwrap().is_empty()
}

fn f3_core_euid() -> u32 {
    unsafe { libc::geteuid() }
}

#[tokio::test]
async fn f3_core_agent_statement_is_complete_and_allows_once() {
    use external_agents::tests::{permission, status, Bridge, SESSION};
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(f3_core_euid(), Method::Passcode);
    let bridge = Bridge::start(phone.owner);
    let request = permission();
    let digest = &request["operation_sha256"];
    bridge.answer(200, status(&[request.clone()]));
    let reply = phone.ask_agent(digest).await.unwrap();
    let statement = f3_core_statement(&reply);
    let issued = statement["issued_at"].as_u64().unwrap();
    assert!(now() - issued < 10);
    assert_eq!(statement, json!({
        "purpose":"yuos-phone-agent-permission-v2", "challenge":reply["challenge"],
        "phone":phone.phone.id, "computer":crate::sysinfo::hostname(),
        "issued_at":issued, "expires_at":issued + 60, "id":"9f2c", "choice":"allow_once",
        "session":SESSION, "option_id":"once",
        "operation_json":request["operation_json"], "operation_sha256":digest,
    }));
    bridge.requests();

    bridge.answer(204, "");
    assert_eq!(phone.sign(&reply).await.unwrap(), json!({"id":"9f2c", "status":"completed"}));
    let decision = json!({"request_id":"9f2c", "option_id":"once", "operation_sha256":digest});
    assert_eq!(bridge.requests(),
        [(format!("POST /api/external-agents/sessions/{SESSION}/permission"), decision)]);
    assert_eq!(f3_core_code(phone.sign(&reply).await), "approval_expired");
    assert!(bridge.requests().is_empty(), "a used statement reached the bridge");
}

#[tokio::test]
async fn f3_core_agent_challenge_refuses_what_the_phone_did_not_show() {
    use external_agents::tests::{permission, status, Bridge};
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(f3_core_euid(), Method::Face);
    let bridge = Bridge::start(phone.owner);
    let digest = permission()["operation_sha256"].clone();
    let with = |changes: Value| {
        let mut request = permission();
        request.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        request
    };
    // Backslashes double when the operation becomes a string in the statement.
    let long = "\\".repeat(32 * 1024);
    let long_digest = crate::crypto::sha256_hex(long.as_bytes());
    for locale in [crate::i18n::Locale::En, crate::i18n::Locale::ZhCn] {
        crate::i18n::set_locale(locale);
        for (pending, digest, code) in [
            (vec![with(json!({"review":"computer", "operation_json":null}))], &digest, "approval_computer_only"),
            (vec![with(json!({"review":"none", "operation_json":null}))], &digest, "approval_too_long"),
            (vec![with(json!({"operation_sha256":"0".repeat(64)}))], &digest, "approval_changed"),
            (vec![with(json!({"options":[{"id":"always","name":"","kind":"allow_always"}]}))], &digest,
             "approval_computer_only"),
            (vec![with(json!({"operation_json":long, "operation_sha256":long_digest}))], &json!(long_digest),
             "approval_computer_only"),
            (vec![], &digest, "approval_not_pending"),
        ] {
            bridge.answer(200, status(&pending));
            assert_eq!(f3_core_code(phone.ask_agent(digest).await), code);
        }
    }
    // A reply that contradicts itself or the protocol names no known reason.
    for changes in [json!({"operation_json":"{}"}), json!({"operation_json":null}), json!({"review":"later"})] {
        bridge.answer(200, status(&[with(changes)]));
        assert!(phone.ask_agent(&digest).await.unwrap_err().data.is_none());
    }
    assert!(phone.ask_agent(&digest).await.unwrap_err().data.is_none(), "the bridge hung up");
    assert!(f3_core_no_challenges());
    assert!(bridge.requests().iter().all(|(line, _)| line.starts_with("GET ")));
}

#[tokio::test]
async fn f3_core_agent_signature_reports_the_bridge_refusal_once() {
    use external_agents::tests::{permission, status, Bridge};
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(f3_core_euid(), Method::Face);
    let bridge = Bridge::start(phone.owner);
    let request = permission();
    for (http, code, known) in [
        (409, "approval_changed", true),
        (404, "approval_not_pending", true),
        (409, "approval_too_long", true),
        (426, "incompatible_protocol_version", false),
    ] {
        bridge.answer(200, status(&[request.clone()]));
        let reply = phone.ask_agent(&request["operation_sha256"]).await.unwrap();
        bridge.answer(http, json!({"error":"refused", "code":code, "hint":"private"}));
        let result = phone.sign(&reply).await;
        if known {
            assert_eq!(f3_core_code(result), code);
        } else {
            let error = result.unwrap_err();
            assert_eq!((error.message.as_str(), error.data), ("refused", None));
        }
        assert_eq!(bridge.requests().len(), 2);
        assert_eq!(f3_core_code(phone.sign(&reply).await), "approval_expired");
    }
}

#[tokio::test]
async fn f3_core_capability_statement_covers_session_task_and_ordered_details() {
    use crate::approvals::{submit_owned_with_context_for_operation, LocalApprovalInvocation};
    use crate::caps::{ConsentContext, Scope, Verb};
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(42_105, Method::Face);
    let passcode = F3Phone::enroll(42_105, Method::Passcode);
    let submit = || submit_owned_with_context_for_operation(Verb::SYS_OBSERVE, Scope::name("hardware"), "session-f3",
        "Check\n清单", None, Some(phone.owner), Some(ConsentContext::Attended), Some(&"a7".repeat(32))).unwrap();
    let unsigned = LocalApprovalInvocation::new("task-f3-61").unwrap().scope(async {
        let id = submit();
        crate::i18n::set_locale(crate::i18n::Locale::ZhCn);
        let review = presentation::get(phone.owner, &id).unwrap();
        assert_eq!(f3_core_code(passcode.ask(&id, review.revision, "allow_session").await), "approval_computer_only");
        let reply = phone.ask(&id, review.revision, "allow_session").await.unwrap();
        let mut statement = f3_core_statement(&reply);
        let permission = &review.permissions[0];
        assert!(review.context.len() > 3);
        let issued = statement["issued_at"].take().as_u64().unwrap();
        assert_eq!(statement, json!({
            "purpose":"yuos-phone-approval-v2", "challenge":reply["challenge"], "phone":phone.phone.id,
            "computer":crate::sysinfo::hostname(), "issued_at":null, "expires_at":issued + 60,
            "id":id, "choice":"allow_session", "revision":review.revision.to_string(), "task_id":"task-f3-61",
            "verb":permission.verb, "label":permission.label, "description":permission.blurb,
            "target":permission.scope.description, "reason":"Check\n清单", "risk":permission.risk,
            "details":review.context,
        }));
        assert_eq!(phone.sign(&reply).await.unwrap(), json!({"id":id, "status":"completed"}));
        let id = submit();
        let revision = presentation::get(phone.owner, &id).unwrap().revision;
        phone.ask(&id, revision, "allow_once").await.unwrap()
    }).await;
    // The task ended, which cancelled the request it was waiting for.
    assert_eq!(f3_core_code(phone.sign(&unsigned).await), "approval_not_pending");
}

#[tokio::test]
async fn f3_core_capability_changes_and_other_decisions_are_told_apart() {
    use crate::approvals::{administrator_session, deny_for_owner, submit_owned};
    use crate::caps::{Scope, Verb};
    let Some(dir) = f3_core_isolated().await else { return };
    let phone = F3Phone::enroll(42_106, Method::Face);

    // The content changed after the phone took its statement.
    let (id, revision) = phone.request("Check the report");
    assert_eq!(f3_core_code(phone.ask(&id, revision + 1, "allow_once").await), "approval_changed");
    let reply = phone.ask(&id, revision, "allow_once").await.unwrap();
    let file = dir.join(format!("caps/approvals/pending/{id}.json"));
    let stored = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, stored.replace("Check the report", "Check the invoice")).unwrap();
    assert_eq!(f3_core_code(phone.sign(&reply).await), "approval_changed");
    assert_eq!(f3_core_code(phone.ask(&id, revision, "allow_once").await), "approval_changed");
    assert!(file.exists() && !phone.granted());

    // Declined meanwhile, in both languages, and a request that never existed.
    for locale in [crate::i18n::Locale::En, crate::i18n::Locale::ZhCn] {
        crate::i18n::set_locale(locale);
        let (id, revision) = phone.request("Check the report");
        let reply = phone.ask(&id, revision, "allow_once").await.unwrap();
        deny_for_owner(&id, None, None, Some(phone.owner)).unwrap();
        assert_eq!(f3_core_code(phone.sign(&reply).await), "approval_not_pending");
        assert_eq!(f3_core_code(phone.ask(&id, revision, "allow_once").await), "approval_not_pending");
    }
    assert_eq!(f3_core_code(phone.ask("ap-0123456789ab", 1, "allow_once").await), "approval_not_pending");

    // Requests that only the computer can decide.
    let administrator = submit_owned(Verb::SYS_OBSERVE, Scope::name("hardware"),
        administrator_session("session-f3"), "Check", None, Some(phone.owner)).unwrap();
    let shown = presentation::get(phone.owner, &administrator).unwrap().revision;
    assert_eq!(f3_core_code(phone.ask(&administrator, shown, "allow_once").await), "approval_computer_only");
    let (long, shown) = phone.request(&"x".repeat(40 * 1024)); // Shown as reason and as detail.
    assert_eq!(f3_core_code(phone.ask(&long, shown, "allow_once").await), "approval_computer_only");
    assert_eq!(f3_core_code(phone.ask(&long, shown, "allow_forever").await), "approval_computer_only");
    assert!(f3_core_no_challenges() && !phone.granted());
}

#[tokio::test]
async fn f3_core_statement_expires_after_sixty_seconds_on_either_clock() {
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(42_107, Method::Face);
    let (id, revision) = phone.request("Check");
    let age = |reply: &Value, elapsed: u64, wall: u64| {
        let mut challenges = CHALLENGES.lock().unwrap();
        let challenge = challenges.get_mut(reply["challenge"].as_str().unwrap()).unwrap();
        let instant = Instant::now().checked_sub(Duration::from_secs(elapsed)).unwrap();
        challenge.issued = Issued { instant, at: now() - wall };
    };
    for (elapsed, wall) in [(60, 0), (0, 60)] {
        let reply = phone.ask(&id, revision, "allow_once").await.unwrap();
        age(&reply, elapsed, wall);
        assert_eq!(f3_core_code(phone.sign(&reply).await), "approval_expired");
        assert!(!phone.granted());
    }
    let reply = phone.ask(&id, revision, "allow_once").await.unwrap();
    age(&reply, 50, 50);
    phone.sign(&reply).await.unwrap();
    assert!(phone.granted());
}

/// The stored challenge ends exactly when the signed text says it does.
fn f3_core_assert_same_deadline(reply: &Value) {
    let statement = f3_core_statement(reply);
    let expires_at = statement["expires_at"].as_u64().unwrap();
    let challenges = CHALLENGES.lock().unwrap();
    let issued = challenges[reply["challenge"].as_str().unwrap()].issued;
    assert_eq!(statement["issued_at"], issued.at);
    assert_eq!(expires_at, issued.at + 60);
    assert!(issued.is_live(Duration::from_millis(59_999), expires_at - 1));
    assert!(!issued.is_live(Duration::ZERO, expires_at));
    assert!(!issued.is_live(Duration::from_secs(60), issued.at));
}

#[tokio::test]
async fn f3_core_challenges_expire_with_their_own_statement() {
    use external_agents::tests::{permission, status, Bridge};
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(f3_core_euid(), Method::Face);
    let bridge = Bridge::start(phone.owner);
    let (id, revision) = phone.request("Check");
    f3_core_assert_same_deadline(&phone.ask(&id, revision, "allow_once").await.unwrap());
    let request = permission();
    bridge.answer(200, status(&[request.clone()]));
    f3_core_assert_same_deadline(&phone.ask_agent(&request["operation_sha256"]).await.unwrap());

    // Time passes between writing the statement and storing its challenge.
    let agent = || Decision::Agent {
        session: external_agents::tests::SESSION.into(),
        request_id: "9f2c".into(),
        option_id: "once".into(),
        operation_sha256: "0".repeat(64),
    };
    bridge.requests();
    for decision in [f3_core_decision(&id, revision), agent()] {
        let issued = Issued { instant: Instant::now(), at: now() - 60 };
        let nonce = random_id();
        let statement = Statement::build(issued, "test", &nonce, &phone.phone,
            PermissionChoice::AllowOnce, json!({"id":"test"})).unwrap();
        let reply = issue(phone.owner, phone.phone.clone(), decision, nonce, statement, issued).unwrap();
        f3_core_assert_same_deadline(&reply);
        assert_eq!(f3_core_code(phone.sign(&reply).await), "approval_expired");
    }
    assert!(!phone.granted() && bridge.requests().is_empty());
}

#[tokio::test]
async fn f3_core_deleted_agent_session_is_not_pending() {
    use external_agents::tests::{Bridge, GONE};
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(f3_core_euid(), Method::Face);
    let bridge = Bridge::start(phone.owner);
    bridge.answer(404, GONE);
    assert_eq!(f3_core_code(phone.ask_agent(&json!("0".repeat(64))).await), "approval_not_pending");
    assert!(f3_core_no_challenges());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn f3_core_only_the_owners_first_valid_signature_counts() {
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(42_108, Method::Face);
    let other = F3Phone::enroll(42_109, Method::Face);
    let (id, revision) = phone.request("Check");

    // A signature by another key is refused and uses the statement up.
    let reply = phone.ask(&id, revision, "allow_once").await.unwrap();
    let forged = sign(other.signature(&reply), &phone.client).await.unwrap_err();
    assert!(forged.data.is_none());
    assert_eq!(f3_core_code(phone.sign(&reply).await), "approval_expired");
    assert!(!phone.granted());

    // Another user cannot submit it, nor use it up.
    let reply = phone.ask(&id, revision, "allow_once").await.unwrap();
    assert_eq!(f3_core_code(sign(phone.signature(&reply), &other.client).await), "approval_expired");

    let submission = phone.signature(&reply);
    let tasks: Vec<_> = (0..16).map(|_| {
        let (submission, client) = (submission.clone(), phone.client.clone());
        tokio::spawn(async move { sign(submission, &client).await })
    }).collect();
    let mut accepted = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(result) => {
                assert_eq!(result, json!({"id":id, "status":"completed"}));
                accepted += 1;
            }
            refused => assert_eq!(f3_core_code(refused), "approval_expired"),
        }
    }
    assert_eq!(accepted, 1);
    assert!(phone.granted());
}

#[tokio::test]
async fn f3_core_two_statements_for_one_request_allow_it_once() {
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(42_110, Method::Face);
    let (id, revision) = phone.request("Check");
    let first = phone.ask(&id, revision, "allow_once").await.unwrap();
    let second = phone.ask(&id, revision, "allow_once").await.unwrap();
    let results = tokio::join!(phone.sign(&first), phone.sign(&second));
    let (accepted, refused) = match results {
        (Ok(accepted), refused) => (accepted, refused),
        (refused, accepted) => (accepted.unwrap(), refused),
    };
    assert_eq!(accepted["status"], "completed");
    assert_eq!(f3_core_code(refused), "approval_not_pending");
}

#[tokio::test]
async fn f3_core_broker_handlers_refuse_other_statement_versions() {
    if f3_core_isolated().await.is_none() {
        return;
    }
    let phone = F3Phone::enroll(42_111, Method::Face);
    let (id, revision) = phone.request("Check");
    for version in [json!(1), json!(3), json!("2"), json!(2.0), Value::Null] {
        let capability = json!({"phone":phone.phone.id, "id":id, "revision":revision,
                                "statement_version":version, "choice":"allow_once"});
        assert!(challenge(capability, &phone.client).await.is_err());
        let agent = json!({"phone":phone.phone.id, "session":external_agents::tests::SESSION,
            "request":"9f2c", "statement_version":version, "operation_sha256":"0".repeat(64)});
        let error = challenge_agent(agent, &phone.client).await.unwrap_err();
        assert!(error.message.starts_with("invalid phone approval"), "{}", error.message);
    }
    assert!(f3_core_no_challenges());
}
