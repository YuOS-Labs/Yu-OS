use super::*;

mod app_sources {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/support/app_sources.rs"
    ));
}

#[test]
fn object_schema_requires_provenance_and_does_not_pollute_operation_schema() {
    let _lock = crate::test_env::lock_env();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("demo");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("app.json"), json!({
        "id":"demo","version":"1","name":{"en":"Demo"},
        "objects":{"entry":{"label":{"en":"Entry"},"resolve":{"operation":"get","id_arg":"key"}}},
        "operations":{"get":{"label":{"en":"Get"},"args":[{"name":"key","kind":"name","required":true}]}}
    }).to_string()).unwrap();
    std::fs::write(
        dir.join("main.py"),
        "raise AssertionError('schema must not execute')\n",
    )
    .unwrap();
    let unverified = find(root.path(), "demo").unwrap();
    assert!(verified_object_schema(&unverified).is_err());
    crate::test_env::sign_test_package(&dir, crate::provenance::PackageKind::App, "demo");
    let app = find_verified(root.path(), "demo").unwrap();
    let schema = verified_object_schema(&app).unwrap();
    assert_eq!(schema["entry"]["resolve"]["operation"], "get");
    assert!(manifest_schema(&app.manifest).get("objects").is_none());
    let help = crate::cli_help::show_app_schema("demo", &app)
        .unwrap()
        .unwrap();
    let help: Value = serde_json::from_str(&help).unwrap();
    assert_eq!(help["objects"], schema);
}

#[test]
fn operation_schema_preserves_literal_defaults() {
    let manifest = Manifest::from_json(
        r#"{
              "id": "defaults",
              "version": "0.1",
              "name": {"en": "Defaults"},
              "operations": {
                "run": {
                  "label": {"en": "Run"},
                  "args": [
                    {"name": "url", "kind": "text", "required": true},
                    {"name": "root", "kind": "path", "binding": "flag",
                     "default": "/workspace"},
                    {"name": "output", "kind": "path", "default": "~/download"},
                    {"name": "verbose", "kind": "bool", "default": false}
                  ]
                }
              }
            }"#,
    )
    .unwrap();

    let schema = operation_schema(&manifest.operations["run"]);
    let parameters = schema["parameters"].as_array().unwrap();

    assert_eq!(parameters[1]["type"], "string");
    assert_eq!(parameters[1]["required"], false);
    assert_eq!(parameters[1]["kind"], "flag");
    assert_eq!(parameters[1]["binding"], "flag");
    assert_eq!(parameters[1]["default"], "/workspace");
    assert_eq!(parameters[2]["type"], "string");
    assert_eq!(parameters[2]["required"], false);
    assert_eq!(parameters[2]["kind"], "positional");
    assert_eq!(parameters[2]["default"], "~/download");
    assert_eq!(parameters[3]["type"], "boolean");
    assert_eq!(parameters[3]["binding"], "flag");
}

#[test]
fn fs_mcp_tools_declare_their_optional_path_defaults() {
    let fs = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("fs").join("app.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        mcp_tool_for_command(&fs, "ls").unwrap().args[0].default,
        Some(serde_json::json!("."))
    );
    assert_eq!(
        mcp_tool_for_command(&fs, "search").unwrap().args[1].default,
        Some(serde_json::json!("/workspace"))
    );
}

#[test]
fn bundled_apps_declare_their_optional_path_defaults() {
    let net = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("net").join("app.json")).unwrap(),
    )
    .unwrap();
    assert!(is_mcp_only_cli(&net));
    let output = &mcp_tool_for_command(&net, "download").unwrap().args[1];
    assert!(output.required);
    assert_eq!(
        output.effective_binding(),
        crate::caps::manifest::ArgBinding::Positional
    );
    assert!(output.default.is_none());
}

#[test]
fn known_first_party_schema_drift_is_resolved_in_manifests() {
    let exec = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("exec").join("app.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        exec.operations["run"]
            .args
            .iter()
            .map(|arg| arg.name.as_str())
            .collect::<Vec<_>>(),
        ["command", "arguments", "timeout", "shell"]
    );
    assert_eq!(
        exec.operations["script"]
            .args
            .iter()
            .map(|arg| arg.name.as_str())
            .collect::<Vec<_>>(),
        ["code", "lang", "file", "timeout"]
    );
    assert_eq!(exec.operations["which"].args[0].name, "name");
    assert_eq!(exec.operations["stop"].args[0].name, "pid");
    let timeout = &exec.operations["run"].args[2];
    assert_eq!(timeout.kind, crate::caps::manifest::ArgKind::Integer);
    assert_eq!(
        timeout.effective_binding(),
        crate::caps::manifest::ArgBinding::Flag
    );
    assert_eq!(timeout.default, Some(serde_json::json!(300)));
    assert_eq!(
        exec.operations["script"].args[1].default,
        Some(serde_json::json!("bash"))
    );

    let fs = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("fs").join("app.json")).unwrap(),
    )
    .unwrap();
    assert!(is_mcp_only_cli(&fs));
    for command in ["rename", "move", "copy"] {
        let tool = mcp_tool_for_command(&fs, command).unwrap();
        assert_eq!(
            tool.args.iter().map(|arg| arg.name.as_str()).collect::<Vec<_>>(),
            ["src", "dst"]
        );
    }
    assert!(mcp_tool_for_command(&fs, "write_bytes").is_ok());
    assert_eq!(
        mcp_tool_for_command(&fs, "read_bytes").unwrap().args[1].effective_binding(),
        crate::caps::manifest::ArgBinding::Flag
    );
}

#[test]
fn slack_schema_preserves_outbound_send_and_brokered_channel_controls() {
    let slack = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("gateway/slack").join("app.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        slack
            .operations
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["reply", "send", "start", "status", "stop"]
    );
    let reply = operation_schema(&slack.operations["reply"]);
    assert_eq!(reply["parameters"][2]["required"], true);
    assert_eq!(reply["parameters"][2]["enum"], serde_json::json!([true]));
    for command in ["status", "start", "stop", "reply"] {
        let args = if command == "reply" {
            BTreeMap::from([
                ("event_id".into(), serde_json::json!("reported-event")),
                ("text".into(), serde_json::json!(["Reviewed reply"])),
                ("confirm".into(), serde_json::json!(true)),
            ])
        } else {
            BTreeMap::new()
        };
        slack
            .resolve_operation_call(
                command,
                &args,
                &crate::caps::args::PathContext {
                    home: "/home/tester".into(),
                    cwd: None,
                },
            )
            .unwrap();
    }
}

#[test]
fn doc_summarize_supports_stdin_and_an_explicit_file_argument() {
    let doc = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("doc").join("app.json")).unwrap(),
    )
    .unwrap();
    assert!(doc.operations["summarize"].stdin);
    let paths = crate::caps::args::PathContext {
        home: "/home/tester".into(),
        cwd: Some("/workspace".into()),
    };
    let stdin = doc.resolve_operation_call("summarize", &BTreeMap::new(), &paths).unwrap();
    assert!(!stdin.values.contains_key("file"));
    let file = doc
        .resolve_operation_call(
            "summarize",
            &BTreeMap::from([("file".into(), json!("a.md"))]),
            &paths,
        )
        .unwrap();
    assert_eq!(file.values["file"], "/workspace/a.md");
}

#[test]
fn network_manager_mcp_validates_commands_and_optional_credential() {
    let network = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("network-manager").join("app.json")).unwrap(),
    )
    .unwrap();
    assert!(network.operations.is_empty());
    for credential in [None, Some("wifi/home")] {
        let mut args = BTreeMap::from([("ssid".to_string(), serde_json::json!("Cafe"))]);
        if let Some(reference) = credential {
            args.insert("credential".to_string(), serde_json::json!(reference));
        }
        let values = network.resolve_mcp_tool_args("network-manager.wifi-connect", &args).unwrap();
        assert_eq!(values["ssid"], "Cafe");
        assert_eq!(values.get("credential").and_then(Value::as_str), credential);
    }
    for (tool, arg) in [
        ("status", None),
        ("wifi-list", None),
        ("connection-list", None),
        ("vpn-list", None),
        (
            "wifi-toggle",
            Some(("state", "off")),
        ),
        (
            "airplane",
            Some(("state", "on")),
        ),
        (
            "wifi-disconnect",
            Some(("device", "wlan0")),
        ),
        (
            "wifi-forget",
            Some(("connection", "Cafe")),
        ),
        ("vpn-up", Some(("profile", "work"))),
        (
            "vpn-down",
            Some(("profile", "work")),
        ),
    ] {
        let args = arg
            .into_iter()
            .map(|(name, value)| (name.to_string(), serde_json::json!(value)))
            .collect();
        network.resolve_mcp_tool_args(&format!("network-manager.{tool}"), &args).unwrap();
    }
}

#[test]
fn search_mcp_provider_choices_are_validated() {
    let search = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("search").join("app.json")).unwrap(),
    )
    .unwrap();
    assert!(search.operations.is_empty());
    for tool in ["search.web", "search.image"] {
        for provider in ["brave", "google", "unknown"] {
            let args = BTreeMap::from([
                ("provider".into(), json!(provider)),
                ("query".into(), json!("yuos")),
            ]);
            let call = search.resolve_mcp_tool_args(tool, &args);
            if provider == "unknown" {
                assert!(call.is_err(), "{tool}: accepted an unknown provider");
            } else {
                assert_eq!(call.unwrap()["provider"], provider, "{tool}");
            }
        }
    }
}

#[test]
fn bundled_schema_exposes_repeatables_choices_and_stdin() {
    let load = |id: &str| {
        Manifest::from_json(
            &std::fs::read_to_string(app_sources::app_dir(id).join("app.json")).unwrap(),
        )
        .unwrap()
    };

    let net = load("net");
    let schema = tool_schema(mcp_tool_for_command(&net, "fetch").unwrap());
    let header = schema["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|arg| arg["name"] == "header")
        .unwrap();
    assert_eq!(header["type"], "array");
    assert_eq!(header["items"]["type"], "string");
    assert_eq!(header["repeatable"], true);
    let download = tool_schema(mcp_tool_for_command(&net, "download").unwrap());
    assert_eq!(download["parameters"][1]["required"], true);
    assert_eq!(download["parameters"][1]["binding"], "positional");

    let calendar = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("calendar").join("app.json")).unwrap(),
    )
    .unwrap();
    let schema = operation_schema(&calendar.operations["today"]);
    assert_eq!(
        schema["parameters"][0]["enum"],
        serde_json::json!(["local", "google", "outlook"])
    );

    let doc = load("doc");
    assert_eq!(
        operation_schema(&doc.operations["summarize"])["stdin"],
        true
    );
}

#[test]
fn operation_schema_preserves_recipient_flag_binding() {
    let manifest = Manifest::from_json(
        r#"{
            "id":"flag-binding-fixture","version":"1","name":{"en":"Flag binding fixture"},
            "operations":{"send":{"label":{"en":"Send"},"args":[
                {"name":"text","kind":"text","required":true},
                {"name":"recipient","kind":"name","binding":"flag"}
            ]}}
        }"#,
    )
    .unwrap();
    let schema = operation_schema(&manifest.operations["send"]);
    assert_eq!(schema["parameters"][1]["binding"], "flag");
    assert_eq!(schema["parameters"][1]["required"], false);
}

#[test]
fn usb_authorize_schema_preserves_conditional_confirmation() {
    let manifest = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("usb-guard").join("app.json")).unwrap(),
    )
    .unwrap();
    assert!(is_mcp_only_cli(&manifest));
    let authorize = tool_schema(mcp_tool_for_command(&manifest, "authorize").unwrap());
    assert_eq!(
        authorize["parameters"][2]["required_when"],
        serde_json::json!({"kind":"arg-equals","arg":"state","value":"off"})
    );
    assert_eq!(authorize["parameters"][2]["binding"], "flag");
    assert_eq!(authorize["parameters"][2]["required"], false);
    assert_eq!(
        authorize["parameters"][2]["enum"],
        serde_json::json!([true])
    );
    assert_eq!(authorize["stdin"], false);
}

#[test]
fn mcp_only_cli_command_lookup_and_schema() {
    use crate::caps::manifest::ArgBinding;
    let manifest = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "kv",
              "version": "0.1",
              "name": {"en": "KV"},
              "mcp": {
                "tools": [
                  {
                    "name": "kv.get",
                    "summary": {"en": "Get a value."},
                    "args": [
                      {"name": "key", "kind": "text", "required": true, "binding": "positional"},
                      {"name": "raw", "kind": "bool", "binding": "flag"}
                    ]
                  }
                ]
              }
            }"#,
    )
    .unwrap();

    // The staged gate: no operations + an mcp service => MCP-only CLI dispatch.
    assert!(is_mcp_only_cli(&manifest));

    // Exact `<app_id>.<command>` lookup; a non-matching command is rejected
    // rather than guessed, and the bare tool name is not a command.
    let tool = mcp_tool_for_command(&manifest, "get").unwrap();
    assert_eq!(tool.name, "kv.get");
    assert_eq!(tool.args[0].effective_binding(), ArgBinding::Positional);
    assert_eq!(tool.args[1].effective_binding(), ArgBinding::Flag);
    assert!(mcp_tool_for_command(&manifest, "missing").is_err());
    assert!(mcp_tool_for_command(&manifest, "kv.get").is_err());

    // The CLI schema is derived from the tool and carries `binding` metadata,
    // and MCP tools take no piped stdin in this foundation.
    let schema = tool_schema(tool);
    assert_eq!(schema["parameters"][0]["binding"], "positional");
    assert_eq!(schema["parameters"][1]["binding"], "flag");
    assert_eq!(schema["stdin"], false);
}

#[test]
fn notify_product_cli_aliases_input_bindings_and_coarse_permission_are_preserved() {
    let manifest = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("notify").join("app.json")).unwrap(),
    )
    .unwrap();
    assert!(is_mcp_only_cli(&manifest));
    assert_eq!(manifest.effective_permissions(), [crate::caps::AppPermission::Notifications]);
    let send = mcp_tool_for_command(&manifest, "send").unwrap();
    let list = mcp_tool_for_command(&manifest, "list").unwrap();
    assert_eq!(send.name, "notify.send");
    assert_eq!(list.name, "notify.list");
    assert!(mcp_tool_for_command(&manifest, "post").is_err());
    assert!(mcp_tool_for_command(&manifest, "close").is_err());
    let values =
        crate::caps::args::bind_cli_args(&send.args, &["Plain message".into(), "--urgent".into()])
            .unwrap();
    assert_eq!(values["message"], "Plain message");
    assert_eq!(values["urgent"], true);
    let values = crate::caps::args::bind_cli_args(&list.args, &[]).unwrap();
    assert_eq!(values["limit"], 20);
    assert_eq!(tool_schema(send)["parameters"][0]["binding"], "positional");
    assert_eq!(tool_schema(send)["parameters"][1]["binding"], "flag");
    assert_eq!(tool_schema(list)["parameters"][0]["type"], "integer");
    assert_eq!(tool_schema(list)["parameters"][0]["binding"], "flag");
    for args in [
        vec!["--owner-uid".into(), "0".into()],
        vec!["--limit".into(), "true".into()],
    ] {
        assert!(crate::caps::args::bind_cli_args(&list.args, &args).is_err());
    }
    let paths = crate::caps::args::PathContext {
        home: "/home/tester".into(),
        cwd: None,
    };
    for field in [
        "owner_uid",
        "source",
        "session",
        "session_id",
        "task_id",
        "confirm",
    ] {
        assert!(manifest
            .resolve_mcp_tool_call(
                &list.name,
                &std::collections::BTreeMap::from([(field.into(), json!("forged"))]),
                &paths,
            )
            .is_err());
    }
}

#[test]
fn an_operation_app_is_not_treated_as_mcp_only() {
    // Staged migration: an App that still declares operations keeps the legacy
    // CLI dispatch even when it also exposes an mcp service.
    let manifest = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "hybrid",
              "version": "0.1",
              "name": {"en": "Hybrid"},
              "operations": {"say": {"label": {"en": "Say"}}},
              "mcp": {"tools": [{"name": "hybrid.say", "summary": {"en": "Say"}}]}
            }"#,
    )
    .unwrap();
    assert!(!is_mcp_only_cli(&manifest));
}
