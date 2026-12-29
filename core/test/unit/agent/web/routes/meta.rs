#[test]
fn advertises_integer_feature_versions() {
    let features = super::features();
    assert_eq!(features["enrollment_code"].as_u64(), Some(2));
    assert_eq!(features["file_digest"].as_u64(), Some(1));
}
