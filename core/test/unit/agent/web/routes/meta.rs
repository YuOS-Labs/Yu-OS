#[test]
fn advertises_integer_feature_versions() {
    let features = super::features();
    assert_eq!(features["enrollment_code"].as_u64(), Some(2));
    assert_eq!(features["file_digest"].as_u64(), Some(1));
}

#[test]
fn f3_core_features_include_all_three_integer_versions() {
    let features = super::features();
    assert_eq!(features["approval_statement"].as_u64(), Some(2));
    assert_eq!(features["enrollment_code"].as_u64(), Some(2));
    assert_eq!(features["file_digest"].as_u64(), Some(1));
}
