use super::*;

#[test]
fn compatibility_range_is_explicit_and_closed() {
    assert_eq!(
        CURRENT_PROTOCOL_VERSION_HEADER_VALUE
            .parse::<u16>()
            .unwrap(),
        CURRENT_PROTOCOL_VERSION
    );
    assert!(ProtocolVersion::CURRENT.is_supported());
    assert!(!ProtocolVersion(MIN_SUPPORTED_PROTOCOL_VERSION - 1).is_supported());
    assert!(!ProtocolVersion(CURRENT_PROTOCOL_VERSION + 1).is_supported());
}

#[test]
fn metadata_round_trips() {
    let json = serde_json::to_string(&ProtocolMetadata::CURRENT).unwrap();
    assert_eq!(
        serde_json::from_str::<ProtocolMetadata>(&json).unwrap(),
        ProtocolMetadata::CURRENT
    );
}

#[test]
fn negotiation_selects_highest_overlap() {
    let client = ProtocolMetadata::CURRENT;
    let future_bridge = ProtocolMetadata {
        min_protocol_version: ProtocolVersion(2),
        protocol_version: ProtocolVersion(CURRENT_PROTOCOL_VERSION + 1),
    };
    assert_eq!(
        client.negotiate_highest(future_bridge),
        Some(ProtocolVersion::CURRENT)
    );

    let v1_only_bridge = ProtocolMetadata {
        min_protocol_version: ProtocolVersion(1),
        protocol_version: ProtocolVersion(1),
    };
    assert_eq!(client.negotiate_highest(v1_only_bridge), None);
    assert!(
        !ProtocolMetadata {
            min_protocol_version: ProtocolVersion(3),
            protocol_version: ProtocolVersion(2),
        }
        .is_valid()
    );
}

#[test]
#[ignore = "F-3 requires desktop approval protocol v6 on both ends"]
fn external_agent_approvals_require_version_six() {
    assert_eq!(CURRENT_PROTOCOL_VERSION, 6);
    assert_eq!(MIN_SUPPORTED_PROTOCOL_VERSION, 6);
    assert_eq!(CURRENT_PROTOCOL_VERSION_HEADER_VALUE, "6");
    assert_eq!(MIN_SUPPORTED_PROTOCOL_VERSION_HEADER_VALUE, "6");
    assert_eq!(ProtocolVersion::CURRENT, ProtocolVersion(6));
    assert_eq!(
        serde_json::to_value(ProtocolMetadata::CURRENT).unwrap(),
        serde_json::json!({"protocol_version": 6, "min_protocol_version": 6})
    );
    assert!(ProtocolVersion(6).is_supported());
    assert!(!ProtocolVersion(5).is_supported());
}
