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
