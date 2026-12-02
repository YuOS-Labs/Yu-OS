use super::*;
use crate::generated::{validate_object_ref, Manifest};
use serde_json::json;

fn reference() -> ObjectRef {
    ObjectRef {
        app_id: "notes".to_string(),
        object_type: "note".to_string(),
        object_id: "x".to_string(),
        revision: None,
    }
}

#[test]
fn canonical_round_trip_and_limits() {
    let r = reference();
    validate(&r).unwrap();
    let uri = format_reference(&r).unwrap();
    assert_eq!(uri, "app://notes/note?id=x");
    let parsed = parse_reference(&uri).unwrap();
    assert_eq!(
        serde_json::to_value(parsed).unwrap(),
        serde_json::to_value(r).unwrap()
    );
    validate_object_ref(&json!({"app_id": "notes", "object_type": "note", "object_id": "x"})).unwrap();
}

#[test]
fn maximum_components_fit_the_uri_ceiling_and_oversized_uris_fail() {
    let value = ObjectRef {
        app_id: "a".repeat(128),
        object_type: "a".repeat(64),
        object_id: "\u{e9}".repeat(512),
        revision: Some("\u{e9}".repeat(64)),
    };
    let uri = format_reference(&value).unwrap();
    assert_eq!(uri.len(), 3669);
    assert!(parse_reference(&uri).is_ok());
    assert!(parse_reference(&format!("app://notes/note?id={}", "x".repeat(4096))).is_err());
}

#[test]
fn legacy_manifests_and_unrevisioned_references_remain_compatible() {
    let value = json!({"id": "notes", "version": "1.0.0", "name": {"en": "Notes"}});
    let manifest: Manifest = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(manifest).unwrap(), value);
    let minimal = serde_json::to_value(reference()).unwrap();
    assert!(minimal.get("revision").is_none());
    assert!(minimal.get("wire_version").is_none());
}

#[test]
fn object_ref_error_is_public_and_implements_standard_error() {
    let error: crate::ObjectRefError = parse_reference("").unwrap_err();
    let error: &dyn std::error::Error = &error;
    assert!(error
        .to_string()
        .starts_with("invalid App object reference:"));
}
