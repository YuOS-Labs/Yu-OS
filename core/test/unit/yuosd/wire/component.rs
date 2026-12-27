use super::ComponentRetire;
use serde_json::{Value, json};

fn cli(parts: &[&str]) -> Result<ComponentRetire, String> {
    ComponentRetire::from_cli(&parts.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

#[test]
fn retire_roundtrip() {
    for name in ["core", "base", "desktop"] {
        let body = json!({"component":name});
        let decoded = serde_json::from_value::<ComponentRetire>(body.clone()).unwrap();
        let parsed = cli(&["retire-component", name]).unwrap();
        for r in [decoded, parsed] {
            let value: &'static str = r.component();
            assert_eq!(value, name);
            assert_eq!(serde_json::to_value(&r).unwrap(), body);
        }
    }
}

#[test]
fn retire_closed_object() {
    for v in [
        Value::Null,
        json!("core"),
        json!(["desktop"]),
        json!({}),
        json!({"component":null}),
        json!({"component":true}),
        json!({"component":1}),
        json!({"component":["base"]}),
        json!({"component":{"base":null}}),
    ] {
        assert!(serde_json::from_value::<ComponentRetire>(v).is_err());
    }
    for key in [
        "uid",
        "owner_uid",
        "session",
        "confirmed",
        "path",
        "command",
        "extra",
    ] {
        assert!(
            serde_json::from_value::<ComponentRetire>(json!({"component":"core",(key):true}))
                .is_err()
        );
    }
    assert!(
        serde_json::from_str::<ComponentRetire>(r#"{"component":"base","component":"desktop"}"#)
            .is_err()
    );
}

#[test]
fn retire_cli_exact() {
    for name in [
        "",
        "CORE",
        "core ",
        "desktop\n",
        "yuos-base",
        "--yes",
        "desktop:amd64",
        "private-path",
    ] {
        assert!(serde_json::from_value::<ComponentRetire>(json!({"component":name})).is_err());
        let err = cli(&["retire-component", name]).unwrap_err();
        assert!(err.contains("retire-component") && !err.contains("private-path"));
    }
    for parts in [
        &[][..],
        &["retire-component"],
        &["core", "retire-component"],
        &["remove", "base"],
        &["retire-component", "core", "--yes"],
    ] {
        assert!(cli(parts).is_err());
    }
}
