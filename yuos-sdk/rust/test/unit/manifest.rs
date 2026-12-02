use super::*;
use serde_json::json;

#[test]
fn valid_coarse_permissions_are_accepted() {
    validate_permissions(&json!({"permissions": []})).unwrap();
    validate_permissions(&json!({"permissions": ["network", "files", "ai", "memory"]})).unwrap();
}

#[test]
fn invalid_or_duplicate_permissions_are_rejected() {
    for invalid in [
        json!({"permissions": "network"}),
        json!({"permissions": ["fs.read"]}),
        json!({"permissions": ["network", "network"]}),
        json!({"permissions": [123]}),
    ] {
        assert!(validate_permissions(&invalid).is_err());
    }
}

