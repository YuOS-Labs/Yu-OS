use super::*;

fn context(paths: &str) -> String {
    format!(r#"{{"app":"yuos-files","intent":"workspace_share","paths":{paths}}}"#)
}

#[test]
fn share_context_yields_unique_absolute_paths() {
    assert_eq!(
        from_context(&context(r#"["/home/a/one","/home/a/two","/home/a/one"]"#)),
        Request::Paths(vec!["/home/a/one".into(), "/home/a/two".into()])
    );
}

#[test]
fn ordinary_ask_context_is_not_a_share() {
    assert_eq!(
        from_context(r#"{"app":"yuos-files","cwd":"/home/a","selection":"/home/a/x"}"#),
        Request::NotShare
    );
    assert_eq!(from_context("not json"), Request::NotShare);
}

#[test]
fn unusable_share_requests_are_invalid_not_chat() {
    let too_many = serde_json::to_string(
        &(0..=MAX_PATHS)
            .map(|index| format!("/home/a/{index}"))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    for paths in [
        "[]",
        r#"["relative/path"]"#,
        r#"["/home/a/one","two"]"#,
        r#"["/home/a/\nforged"]"#,
        r#"[7]"#,
        r#""/home/a/one""#,
        too_many.as_str(),
    ] {
        assert_eq!(from_context(&context(paths)), Request::Invalid, "{paths}");
    }
    assert_eq!(
        from_context(r#"{"intent":"workspace_share"}"#),
        Request::Invalid
    );
}

#[test]
fn control_line_round_trips_and_rejects_other_commands() {
    let paths = vec![
        "/home/a/with space".to_string(),
        "/home/a/\"quoted\" é".to_string(),
    ];
    let line = command(&paths);
    assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
    assert_eq!(parse_command(line.trim()), Some(paths));
    assert_eq!(parse_command("open-view workspaces"), None);
    assert_eq!(parse_command(r#"workspace-share ["relative"]"#), None);
    assert_eq!(parse_command("workspace-share {}"), None);
}
