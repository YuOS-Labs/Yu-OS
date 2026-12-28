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
///
/// F-18: the current signature takes the public key text alone, so the other
/// inputs are dropped here. When version 2 lands, replace the body with a call
/// that passes all four inputs, and remove the `F-18` ignores below.
fn enrollment_code(id: &str, point: &[u8], method: Method, name: &str) -> String {
    let _ = (id, method, name);
    match_code(&URL_SAFE_NO_PAD.encode(point))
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
#[ignore = "F-18 enrollment code version 2 is not implemented"]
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
#[ignore = "F-18 enrollment code version 2 is not implemented"]
fn code_changes_with_the_unlock_method() {
    let code = |method| enrollment_code(ID, &synthetic_point(), method, NAME);
    assert_ne!(code(Method::Face), code(Method::Fingerprint));
    assert_ne!(code(Method::Face), code(Method::Passcode));
    assert_ne!(code(Method::Fingerprint), code(Method::Passcode));
}

#[test]
#[ignore = "F-18 enrollment code version 2 is not implemented"]
fn code_changes_with_the_phone_name() {
    assert_ne!(
        enrollment_code(ID, &synthetic_point(), Method::Face, "Test phonf"),
        sample_code()
    );
}

#[test]
#[ignore = "F-18 enrollment code version 2 is not implemented"]
fn code_matches_the_face_vector() {
    assert_eq!(sample_code(), "WY2A-ZBYD-FIU6-ONCC");
}

#[test]
#[ignore = "F-18 enrollment code version 2 is not implemented"]
fn code_matches_the_passcode_vector() {
    assert_eq!(
        enrollment_code(ID, &synthetic_point(), Method::Passcode, NAME),
        "MGND-LDT6-PXDE-PWTV"
    );
}

#[test]
#[ignore = "F-18 enrollment code version 2 is not implemented"]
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
#[ignore = "F-18 enrollment code version 2 is not implemented"]
fn enrollment_accepts_code_version_2() {
    let mut request = enroll_body();
    request["code_version"] = json!(2);
    let body = serde_json::from_value::<body::PhoneApprovalEnroll>(request.clone())
        .expect("a version 2 enrollment must be accepted");
    assert_eq!(serde_json::to_value(body).unwrap(), request);
}

#[test]
#[ignore = "F-18 enrollment code version 2 is not implemented"]
fn enrollment_rejects_a_missing_code_version() {
    assert!(
        serde_json::from_value::<body::PhoneApprovalEnroll>(enroll_body()).is_err(),
        "an enrollment without code_version must be rejected"
    );
}
