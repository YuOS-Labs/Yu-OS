use super::*;

#[test]
fn legacy_owner_override_still_sets_an_app_limit() {
    let ovr = UserOverride {
        ai: Some(AiOverride {
            budget: Some(AiBudgetOverride {
                monthly_units: Some(250),
            }),
        }),
    };
    assert_eq!(monthly_limit(Some(&ovr)), 250);
    assert_eq!(monthly_limit(None), 0);
}

#[test]
fn load_missing_file_returns_none() {
    let tmp = std::env::temp_dir().join(format!(
        "yuos-overrides-test-missing-{}",
        std::process::id()
    ));
    let prev = std::env::var_os("YUOS_USER_CONFIG_DIR");
    std::env::set_var("YUOS_USER_CONFIG_DIR", &tmp);
    let got = load("never-existed");
    match prev {
        Some(v) => std::env::set_var("YUOS_USER_CONFIG_DIR", v),
        None => std::env::remove_var("YUOS_USER_CONFIG_DIR"),
    }
    assert_eq!(got.unwrap(), None);
}

#[test]
fn load_reads_the_limit_from_an_older_file() {
    let tmp = std::env::temp_dir().join(format!(
        "yuos-overrides-test-full-{}",
        std::process::id()
    ));
    let apps = tmp.join("apps");
    fs::create_dir_all(&apps).unwrap();
    let body = r#"{
        "disabled": false,
        "ai": {
            "budget": {"monthly_units": 50},
            "safety": "strict",
            "origins": ["trusted"]
        }
    }"#;
    fs::write(apps.join("widget.json"), body).unwrap();

    let prev = std::env::var_os("YUOS_USER_CONFIG_DIR");
    std::env::set_var("YUOS_USER_CONFIG_DIR", &tmp);
    let got = load("widget");
    match prev {
        Some(v) => std::env::set_var("YUOS_USER_CONFIG_DIR", v),
        None => std::env::remove_var("YUOS_USER_CONFIG_DIR"),
    }

    let ovr = got.unwrap().unwrap();
    assert_eq!(monthly_limit(Some(&ovr)), 50);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn load_malformed_file_errors() {
    let tmp = std::env::temp_dir().join(format!(
        "yuos-overrides-test-bad-{}",
        std::process::id()
    ));
    let apps = tmp.join("apps");
    fs::create_dir_all(&apps).unwrap();
    fs::write(apps.join("widget.json"), "{not json").unwrap();

    let prev = std::env::var_os("YUOS_USER_CONFIG_DIR");
    std::env::set_var("YUOS_USER_CONFIG_DIR", &tmp);
    let got = load("widget");
    match prev {
        Some(v) => std::env::set_var("YUOS_USER_CONFIG_DIR", v),
        None => std::env::remove_var("YUOS_USER_CONFIG_DIR"),
    }

    assert!(got.is_err());
    let _ = fs::remove_dir_all(&tmp);
}
