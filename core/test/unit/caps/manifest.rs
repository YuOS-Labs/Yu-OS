use super::*;

mod app_sources {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/support/app_sources.rs"
    ));
}

fn parse(s: &str) -> Manifest {
    Manifest::from_json(s).expect("manifest should be valid")
}

#[test]
fn files_tools_accept_paths_and_declare_coarse_permissions() {
    use crate::caps::AppPermission;
    let manifest = parse(
        &std::fs::read_to_string(app_sources::app_dir("yuos-files").join("app.json")).unwrap(),
    );
    let args = BTreeMap::from([("path".into(), serde_json::json!("/work/document"))]);
    for tool in ["files.reveal", "files.metadata", "files.summarize"] {
        let call = manifest.resolve_mcp_tool_call(tool, &args, &test_paths()).unwrap();
        assert_eq!(call.values["path"], "/work/document");
    }
    for permission in [AppPermission::Files, AppPermission::Apps, AppPermission::Ai, AppPermission::Memory] {
        assert!(manifest.permissions.contains(&permission));
    }
}

fn test_paths() -> crate::caps::args::PathContext {
    crate::caps::args::PathContext {
        home: "/home/test".into(),
        cwd: Some("/workspace".into()),
    }
}

#[test]
fn editor_tools_accept_optional_open_path_and_declare_coarse_permissions() {
    let manifest = parse(
        &std::fs::read_to_string(app_sources::app_dir("yuos-edit").join("app.json")).unwrap(),
    );
    use crate::caps::AppPermission;
    let paths = test_paths();
    let open = manifest.resolve_mcp_tool_call("edit.open", &BTreeMap::new(), &paths).unwrap();
    assert!(!open.values.contains_key("path"));
    let args = BTreeMap::from([("path".into(), serde_json::json!("/work/document"))]);
    for tool in ["edit.open", "edit.summarize"] {
        let call = manifest.resolve_mcp_tool_call(tool, &args, &paths).unwrap();
        assert_eq!(call.values["path"], "/work/document");
    }
    let mut permissions = manifest.effective_permissions();
    permissions.sort_unstable();
    assert_eq!(permissions, [AppPermission::Files, AppPermission::Apps, AppPermission::Ai]);
}

#[test]
fn minimal_manifest_parses() {
    let m = parse(
        r#"{
              "id": "fs",
              "version": "0.2.0",
              "name": {"en": "Files"}
            }"#,
    );
    assert_eq!(m.id, "fs");
    assert_eq!(m.runtime, Runtime::Python);
    assert!(m.operations.is_empty());
}

#[test]
fn localized_manifest_text_requires_an_explicit_locale_map() {
    let error = Manifest::from_json(r#"{"id":"fs","version":"0.2.0","name":"Files"}"#).unwrap_err();
    assert!(matches!(error, ManifestError::Json(_)));
}

#[test]
fn invalid_id_rejected() {
    let err = Manifest::from_json(r#"{"id":"FS!","version":"0","name": {"en": "X"}}"#).unwrap_err();
    assert!(matches!(err, ManifestError::InvalidId(_)));
}

#[test]
fn unknown_coarse_permission_rejected_at_parse_time() {
    let err = Manifest::from_json(
        r#"{"id":"fs","version":"1","name":{"en":"Files"},"permissions":["fs.nonsense"]}"#,
    ).unwrap_err();
    assert!(matches!(err, ManifestError::Json(_)));
}

#[test]
fn retired_mail_verbs_do_not_load_as_authority() {
    use crate::caps::Verb;

    for verb in ["mail.accounts", "mail.read", "mail.draft", "mail.send"] {
        assert!(Verb::parse(verb).is_none());
        let stored: crate::caps::CapSet = serde_json::from_value(serde_json::json!([
            {"verb":verb,"scope":{"kind":"wild"}},
            {"verb":"fs.write","scope":{"kind":"path","value":"/tmp/a"}}
        ])).unwrap();
        assert_eq!(stored.iter().map(|cap| cap.verb).collect::<Vec<_>>(), [Verb::FS_WRITE]);
    }
}



#[test]
fn duplicate_arg_rejected() {
    let err = Manifest::from_json(
        r#"{
              "id": "fs",
              "version": "0.1",
              "name": {"en": "Files"},
              "operations": {
                "x": {
                  "label": {"en": "X"},
                  "args": [
                    {"name": "p", "kind": "path"},
                    {"name": "p", "kind": "path"}
                  ]
                }
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(err, ManifestError::DuplicateArg { .. }));
}

#[test]
fn missing_english_in_top_level_name_rejected() {
    let err = Manifest::from_json(
        r#"{
              "id": "fs",
              "version": "0.1",
              "name": {"zh-CN": "文件"}
            }"#,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ManifestError::TopLevelTextInvalid { field: "name", .. }
    ));
}

#[test]
fn missing_english_in_op_label_rejected() {
    let err = Manifest::from_json(
        r#"{
              "id": "fs",
              "version": "0.1",
              "name": {"en": "Files"},
              "operations": {
                "ls": {
                  "label": {"zh-CN": "列表"}
                }
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ManifestError::LocalizedTextInvalid { field: "label", .. }
    ));
}

#[test]
fn operation_call_resolves_relative_path_arguments() {
    let m = parse(
        r#"{
              "id": "fs",
              "version": "0.1",
              "name": {"en": "Files"},
              "operations": {
                "rm": {
                  "label": {"en": "Delete"},
                  "args": [{"name": "path", "kind": "path", "required": true}]
                }
              }
            }"#,
    );
    let mut args = BTreeMap::new();
    args.insert("path".to_string(), serde_json::json!("x.md"));
    let call = m.resolve_operation_call("rm", &args, &test_paths()).unwrap();
    assert_eq!(call.values["path"], "/workspace/x.md");
    assert!(call.defaulted.is_empty());
}

#[test]
fn operation_call_uses_literal_arg_default() {
    let manifest = parse(
        r#"{
              "id": "fs",
              "version": "0.1",
              "name": {"en": "Files"},
              "operations": {
                "search": {
                  "label": {"en": "Search"},
                  "args": [
                    {"name": "query", "kind": "text", "required": true},
                    {"name": "path", "kind": "path", "default": "/workspace"}
                  ]
                }
              }
            }"#,
    );
    let mut args = BTreeMap::new();
    args.insert("query".to_string(), serde_json::json!("needle"));

    let call = manifest.resolve_operation_call("search", &args, &test_paths()).unwrap();
    assert_eq!(call.values["query"], "needle");
    assert_eq!(call.values["path"], "/workspace");
    assert_eq!(call.defaulted, ["path"]);
}

#[test]
fn removed_derived_defaults_are_rejected() {
    let error = Manifest::from_json(
        r#"{
              "id": "net",
              "version": "0.1",
              "name": {"en": "Network"},
              "operations": {
                "download": {
                  "label": {"en": "Download"},
                  "args": [
                    {"name": "url", "kind": "text", "required": true},
                    {"name": "output", "kind": "path",
                     "default_from": {"arg": "url"}}
                  ]
                }
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(error, ManifestError::Json(_)));
}

#[test]
fn invalid_arg_defaults_are_rejected() {
    let wrong_type = Manifest::from_json(
        r#"{
              "id": "fs",
              "version": "0.1",
              "name": {"en": "Files"},
              "operations": {
                "ls": {
                  "label": {"en": "List"},
                  "args": [{"name": "path", "kind": "path", "default": 42}]
                }
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(
        wrong_type,
        ManifestError::ArgDefaultInvalid { .. }
    ));

    let required_default = Manifest::from_json(
        r#"{
              "id": "net",
              "version": "0.1",
              "name": {"en": "Network"},
              "operations": {
                "download": {
                  "label": {"en": "Download"},
                  "args": [
                    {"name": "output", "kind": "path",
                     "required": true, "default": "/tmp/output"}
                  ]
                }
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(
        required_default,
        ManifestError::ArgDefaultInvalid { .. }
    ));
}

#[test]
fn null_defaults_and_ambiguous_positionals_are_rejected() {
    for arg in [r#"{"name":"value","kind":"text","default":null}"#] {
        let body = format!(
            r#"{{
                "id":"defaults","version":"0.1","name": {{"en": "Defaults"}},
                "operations":{{"run":{{"label": {{"en": "Run"}},"args":[{arg}]}}}}
            }}"#
        );
        assert!(Manifest::from_json(&body).is_err());
    }

    let ambiguous = Manifest::from_json(
        r#"{
            "id":"ambiguous","version":"0.1","name": {"en": "Ambiguous"},
            "operations":{"run":{"label": {"en": "Run"},"args":[
                {"name":"destination","kind":"name"},
                {"name":"text","kind":"text","required":true}
            ]}}
        }"#,
    )
    .unwrap_err();
    assert!(matches!(ambiguous, ManifestError::ArgDefaultInvalid { .. }));
}

#[test]
fn mcp_tool_defaults_feed_arguments() {
    let manifest = Manifest::from_json(
        r#"{
              "schema_version": 2,
            "id":"session-defaults","version":"0.1","name": {"en": "Session defaults"},
            "mcp":{"tools":[{
                "name":"session-defaults.read","summary": {"en": "Read"},
                "args":[
                    {"name":"key","kind":"name","default":"primary"},
                    {"name":"limit","kind":"integer","default":10}
                ]
            }]}
        }"#,
    )
    .unwrap();
    let resolved = manifest
        .resolve_mcp_tool_args("session-defaults.read", &BTreeMap::new())
        .unwrap();
    assert_eq!(resolved["key"], serde_json::json!("primary"));
    assert_eq!(resolved["limit"], serde_json::json!(10));
}

#[test]
fn fs_mcp_manifest_requires_content_and_resolves_relative_paths() {
    let manifest =
        parse(&std::fs::read_to_string(app_sources::app_dir("fs").join("app.json")).unwrap());
    assert!(manifest.operations.is_empty());
    let directory = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let root = directory.path().canonicalize().unwrap();
    let root = root.to_str().unwrap();
    let note = format!("{root}/note.txt");
    let paths = crate::caps::args::PathContext {
        home: "/home/test".into(),
        cwd: Some(root.into()),
    };
    let ls = manifest
        .resolve_mcp_tool_call("fs.ls", &BTreeMap::new(), &paths)
        .unwrap();
    assert_eq!(ls.values["path"], serde_json::json!(root));
    for tool in ["fs.write", "fs.write_bytes"] {
        let mut args = BTreeMap::from([("path".into(), serde_json::json!("note.txt"))]);
        assert!(manifest.resolve_mcp_tool_call(tool, &args, &paths).is_err());
        args.insert("content".into(), serde_json::json!(""));
        let call = manifest.resolve_mcp_tool_call(tool, &args, &paths).unwrap();
        assert_eq!(call.values["content"], serde_json::json!(""));
        assert_eq!(call.values["path"], note);
    }
    for tool in ["fs.stat", "fs.tag"] {
        let mut args = BTreeMap::from([("path".into(), serde_json::json!("note.txt"))]);
        if tool == "fs.tag" {
            args.insert("tags".into(), serde_json::json!(["blue"]));
        }
        let call = manifest.resolve_mcp_tool_call(tool, &args, &paths).unwrap();
        assert_eq!(call.values["path"], note);
    }
}

#[test]
fn fs_mcp_cli_content_binds_without_operations_or_stdin() {
    let manifest =
        parse(&std::fs::read_to_string(app_sources::app_dir("fs").join("app.json")).unwrap());
    let paths = crate::caps::args::PathContext {
        home: "/home/test".into(),
        cwd: Some(std::env::current_dir().unwrap().to_str().unwrap().into()),
    };
    for command in ["write", "write_bytes"] {
        let tool = crate::apps::mcp_tool_for_command(&manifest, command).unwrap();
        for content in ["", "--literal\nUnicode: é", "AAEC"] {
            let argv = [
                format!("--content={content}"),
                "--".into(),
                "--output".into(),
            ];
            let supplied = crate::caps::args::bind_supplied_cli_args(&tool.args, &argv).unwrap();
            let call = manifest
                .resolve_mcp_tool_call(&tool.name, &supplied, &paths)
                .unwrap();
            assert_eq!(call.values["content"], serde_json::json!(content));
            assert!(call.values["path"].as_str().unwrap().ends_with("/--output"));
        }
        assert!(crate::caps::args::bind_supplied_cli_args(
            &tool.args,
            &["file".into(), "--stdin".into()],
        )
        .is_err());
    }
    let tool = crate::apps::mcp_tool_for_command(&manifest, "tag").unwrap();
    let supplied = crate::caps::args::bind_supplied_cli_args(
        &tool.args,
        &["file".into(), "reviewed".into(), "blue".into()],
    )
    .unwrap();
    assert_eq!(supplied["tags"], serde_json::json!(["reviewed", "blue"]));
}




#[test]
fn conditional_requiredness_applies_on_operations_and_mcp() {
    use serde_json::json;

    for mcp in [false, true] {
        for condition in [
            json!({"kind":"arg-present","arg":"mode"}),
            json!({"kind":"arg-equals","arg":"mode","value":"remote"}),
            json!({"kind":"arg-not-equals","arg":"mode","value":"local"}),
        ] {
            let args = json!([
                {"name":"mode","kind":"name","binding":"flag"},
                {"name":"resource","kind":"name","binding":"flag","required_when":condition},
            ]);
            let mut value = json!({
                "schema_version":2,"id":"conditional","version":"1","name":{"en":"Conditional"},
            });
            if mcp {
                value["mcp"] = json!({"tools":[{"name":"conditional.inspect","summary":{"en":"Inspect"},"args":args}]});
            } else {
                value["operations"] = json!({"inspect":{"label":{"en":"Inspect"},"args":args}});
            }
            let manifest = parse(&value.to_string());
            let paths = test_paths();
            let resolve = |args: &BTreeMap<String, serde_json::Value>| {
                if mcp {
                    manifest.resolve_mcp_tool_call("conditional.inspect", args, &paths)
                } else {
                    manifest.resolve_operation_call("inspect", args, &paths)
                }
            };
            assert!(resolve(&BTreeMap::new()).unwrap().values.is_empty());
            let mut active = BTreeMap::from([("mode".into(), json!("remote"))]);
            assert!(resolve(&active).is_err());
            active.insert("resource".into(), json!("hardware"));
            assert_eq!(resolve(&active).unwrap().values, active);
            active.remove("mode");
            assert!(resolve(&active).is_err());
        }
    }
}




#[test]
fn operation_call_resolves_every_repeatable_path() {
    let manifest = Manifest::from_json(
        r#"{
            "id":"repeat","version":"0.1","name": {"en": "Repeat"},
            "operations":{"read":{"label": {"en": "Read"},"args":[
                {"name":"path","kind":"path","binding":"flag","repeatable":true}
            ]}}
        }"#,
    )
    .unwrap();
    let args = BTreeMap::from([(
        "path".to_string(),
        serde_json::json!(["a", "b"]),
    )]);
    let resolved = manifest.resolve_operation_call("read", &args, &test_paths()).unwrap();
    assert_eq!(resolved.values["path"], serde_json::json!(["/workspace/a", "/workspace/b"]));
}


#[test]
fn python_and_rust_share_url_host_scope_vectors() {
    let vectors: Vec<serde_json::Value> = serde_json::from_str(
        &std::fs::read_to_string(
            app_sources::source_root().join("tests/shared/vectors/url_host_scope_vectors.json"),
        )
        .unwrap(),
    )
    .unwrap();
    for vector in vectors {
        let url = vector["url"].as_str().unwrap();
        let resolved = canonical_url_and_scope(url);
        if vector["error"].as_bool().unwrap_or(false) {
            assert!(resolved.is_none(), "accepted {url}");
        } else {
            let canonical_url = vector["canonical_url"].as_str().unwrap();
            let expected = vector["scope"].as_str().unwrap();
            let (url_value, scope) = resolved.unwrap();
            assert_eq!(url_value, canonical_url, "{url}");
            assert_eq!(scope, Scope::host(expected), "{url}");
        }
    }
}

#[test]
fn destructive_confirmation_is_required_and_true_in_mcp_calls() {
    let manifest = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("firewall-manager").join("app.json"))
            .unwrap(),
    )
    .unwrap();
    let paths = crate::caps::args::PathContext {
        home: "/home/test".into(),
        cwd: Some("/workspace".into()),
    };
    for (tool, mut args) in [
        ("firewall-manager.clear", BTreeMap::new()),
        (
            "firewall-manager.restore",
            BTreeMap::from([(
                "backup_token".to_string(),
                serde_json::json!("0123456789abcdef0123456789abcdef"),
            )]),
        ),
    ] {
        assert!(manifest.resolve_mcp_tool_call(tool, &args, &paths).is_err());
        for invalid in [
            serde_json::json!(false),
            serde_json::json!(null),
            serde_json::json!(0),
            serde_json::json!(1),
            serde_json::json!("true"),
        ] {
            args.insert("confirm".to_string(), invalid);
            assert!(manifest.resolve_mcp_tool_call(tool, &args, &paths).is_err());
        }
        args.insert("confirm".to_string(), serde_json::json!(true));
        let confirmed = manifest.resolve_mcp_tool_call(tool, &args, &paths).unwrap();
        assert_eq!(confirmed.values["confirm"], serde_json::json!(true));
    }
}

#[test]
fn usb_authorize_conditionally_requires_true_confirmation() {
    let manifest = Manifest::from_json(
        &std::fs::read_to_string(app_sources::app_dir("usb-guard").join("app.json")).unwrap(),
    )
    .unwrap();
    let paths = crate::caps::args::PathContext {
        home: "/home/test".into(),
        cwd: Some("/workspace".into()),
    };
    let base = |state| {
        BTreeMap::from([
            ("device".to_string(), serde_json::json!("1-2")),
            ("state".to_string(), serde_json::json!(state)),
        ])
    };
    let enabled = manifest
        .resolve_mcp_tool_call("usb-guard.authorize", &base("on"), &paths)
        .unwrap();
    assert!(!enabled.values.contains_key("confirm"));
    let mut unnecessary = base("on");
    unnecessary.insert("confirm".to_string(), serde_json::json!(true));
    assert!(manifest
        .resolve_mcp_tool_call("usb-guard.authorize", &unnecessary, &paths)
        .is_err());

    assert!(manifest
        .resolve_mcp_tool_call("usb-guard.authorize", &base("off"), &paths)
        .is_err());
    let mut denied = base("off");
    for invalid in [
        serde_json::json!(false),
        serde_json::json!(null),
        serde_json::json!(0),
        serde_json::json!(1),
        serde_json::json!("true"),
    ] {
        denied.insert("confirm".to_string(), invalid);
        assert!(manifest
            .resolve_mcp_tool_call("usb-guard.authorize", &denied, &paths)
            .is_err());
    }
    denied.insert("confirm".to_string(), serde_json::json!(true));
    let disabled = manifest
        .resolve_mcp_tool_call("usb-guard.authorize", &denied, &paths)
        .unwrap();
    assert_eq!(disabled.values["confirm"], true);
}

#[test]
fn invalid_conditional_requiredness_is_rejected() {
    for args in [
        r#"[
          {"name":"mode","kind":"name","required":true},
          {"name":"confirm","kind":"bool","required":true,
           "required_when":{"kind":"arg-equals","arg":"mode","value":"off"}}
        ]"#,
        r#"[
          {"name":"confirm","kind":"bool",
           "required_when":{"kind":"arg-equals","arg":"mode","value":"off"}},
          {"name":"mode","kind":"name","required":true}
        ]"#,
        r#"[
          {"name":"mode","kind":"name","required":true},
          {"name":"confirm","kind":"bool","default":false,
           "required_when":{"kind":"arg-equals","arg":"mode","value":"off"}}
        ]"#,
        r#"[
          {"name":"mode","kind":"name","required":true},
          {"name":"confirm","kind":"bool",
           "required_when":{"kind":"arg-equals","arg":"mode","value":false}}
        ]"#,
    ] {
        let body = format!(
            r#"{{
              "id":"bad-condition","version":"1","name": {{"en": "Bad"}},
              "operations":{{"run":{{"label": {{"en": "Run"}},"args":{args}}}}}
            }}"#
        );
        assert!(Manifest::from_json(&body).is_err(), "accepted {args}");
    }
}

#[test]
fn ambiguous_repeatable_declarations_are_rejected() {
    for arg in [
        r#"{"name":"toggle","kind":"bool","repeatable":true}"#,
        r#"{"name":"first","kind":"text","repeatable":true},
            {"name":"later","kind":"text"}"#,
    ] {
        let body = format!(
            r#"{{
                "id":"bad-repeat","version":"0.1","name": {{"en": "Bad repeat"}},
                "operations":{{"run":{{"label": {{"en": "Run"}},"args":[{arg}]}}}}
            }}"#
        );
        assert!(Manifest::from_json(&body).is_err(), "accepted {arg}");
    }
}

#[test]
fn positional_default_gaps_and_removed_aliases_are_rejected() {
    for args in [
        r#"[
          {"name":"optional","kind":"text"},
          {"name":"later","kind":"text","default":"value"}
        ]"#,
        r#"[
          {"name":"first","kind":"text","binding":"flag","aliases":["-x"]},
          {"name":"second","kind":"text","binding":"flag","aliases":["-x"]}
        ]"#,
        r#"[
          {"name":"text","kind":"text","repeatable":true},
          {"name":"target","kind":"name","binding":"flag","positional_alias":true}
        ]"#,
        r#"[
          {"name":"text","kind":"text","required":false},
          {"name":"target","kind":"name","binding":"flag","positional_alias":true}
        ]"#,
    ] {
        let body = format!(
            r#"{{
              "id":"bad-layout","version":"1","name": {{"en": "Bad"}},
              "operations":{{"run":{{"label": {{"en": "Run"}},"args":{args}}}}}
            }}"#
        );
        assert!(Manifest::from_json(&body).is_err(), "accepted {args}");
    }
}



#[test]
fn operation_call_rejects_missing_required_arg() {
    let m = parse(
        r#"{
              "id": "fs",
              "version": "0.1",
              "name": {"en": "Files"},
              "operations": {
                "rm": {
                  "label": {"en": "Delete"},
                  "args": [{"name": "path", "kind": "path", "required": true}]
                }
              }
            }"#,
    );
    let err = m.resolve_operation_call("rm", &BTreeMap::new(), &test_paths()).unwrap_err();
    match err {
        ManifestError::NeedInvalid { op, detail, .. } => {
            assert_eq!(op, "rm");
            assert!(detail.contains("required"));
        }
        other => panic!("expected NeedInvalid, got {other:?}"),
    }
}

#[test]
fn runtime_default_is_python() {
    let m = parse(r#"{"id":"x","version":"0","name": {"en": "X"}}"#);
    assert_eq!(m.runtime, Runtime::Python);
    assert_eq!(m.runtime.default_entry(), "main.py");
}

#[test]
fn full_example_round_trips() {
    let src = r#"{
          "id": "fs",
          "version": "0.2.0",
          "name": {"en": "Files"},
          "summary": {"en": "Browse, read, write, and search files."},
          "icon": "📁",
          "runtime": "python",
          "entry": "main.py",
          "permissions": ["files"],
          "operations": {
            "ls": {
              "label": {"en": "List files"},
              "summary": {"en": "Show the names of files inside a folder."},
              "args": [{"name":"path","kind":"path","required":true}]
            },
            "mv": {
              "label": {"en": "Move a file"},
              "args": [
                {"name":"src","kind":"path","required":true},
                {"name":"dst","kind":"path","required":true}
              ]
            }
          }
        }"#;
    let m = Manifest::from_json(src).unwrap();
    let json = serde_json::to_string(&m).unwrap();
    let back = Manifest::from_json(&json).unwrap();
    assert_eq!(back.id, m.id);
    assert_eq!(back.operations.len(), m.operations.len());
    assert_eq!(back.operations["mv"].args.len(), 2);
    assert_eq!(back.permissions, [crate::caps::AppPermission::Files]);
}

// ---------------------------------------------------------------
// AI policy block
// ---------------------------------------------------------------

#[test]
fn ai_block_with_valid_policy_parses() {
    let m = Manifest::from_json(
        r#"{
              "id": "summarize",
              "version": "0.1",
              "name": {"en": "Summarize"},
              "permissions": ["ai"],
              "ai": {
                "safety": "strict",
                "origins": ["external-content"]
              },
              "operations": {
                "run": {
                  "label": {"en": "Summarize text"}
                }
              }
            }"#,
    )
    .unwrap();
    let policy = m.ai.as_ref().unwrap();
    assert_eq!(policy.safety, AiSafety::Strict);
    assert_eq!(policy.origins, vec![PromptOrigin::ExternalContent]);
    assert!(!serde_json::to_value(policy).unwrap().as_object().unwrap().contains_key("budget"));
}


#[test]
fn ai_bypass_is_not_a_coarse_permission() {
    let error = Manifest::from_json(r#"{
        "id":"rogue","version":"1","name":{"en":"Rogue"},"permissions":["ai.bypass"]
    }"#).unwrap_err();
    assert!(matches!(error, ManifestError::Json(_)));
}

#[test]
fn ai_block_with_empty_origins_rejected() {
    let err = Manifest::from_json(
        r#"{
              "id": "summarize",
              "version": "0.1",
              "name": {"en": "Summarize"},
              "ai": {
                "budget": {"monthly_units": 1},
                "safety": "strict",
                "origins": []
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(err, ManifestError::AiPolicyNoOrigins));
}

#[test]
fn ai_origins_default_to_trusted() {
    let m = Manifest::from_json(
        r#"{
              "id": "summarize",
              "version": "0.1",
              "name": {"en": "Summarize"},
              "ai": {
                "budget": {"monthly_units": 1},
                "safety": "strict"
              }
            }"#,
    )
    .unwrap();
    let policy = m.ai.as_ref().unwrap();
    assert_eq!(policy.origins, vec![PromptOrigin::Trusted]);
}

#[test]
fn ai_tools_default_to_empty_list() {
    let m = Manifest::from_json(
        r#"{
              "id": "summarize",
              "version": "0.1",
              "name": {"en": "Summarize"},
              "ai": {
                "budget": {"monthly_units": 1},
                "safety": "strict",
                "origins": ["trusted"]
              }
            }"#,
    )
    .unwrap();
    let policy = m.ai.as_ref().unwrap();
    assert!(policy.tools.is_empty());
}

#[test]
fn ai_tools_duplicate_entry_rejected() {
    let err = Manifest::from_json(
        r#"{
              "id": "summarize",
              "version": "0.1",
              "name": {"en": "Summarize"},
              "ai": {
                "budget": {"monthly_units": 1},
                "safety": "strict",
                "origins": ["trusted"],
                "tools": ["fs.read_text", "kv.get", "fs.read_text"]
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(err, ManifestError::AiDuplicateTool { ref name } if name == "fs.read_text"));
}

#[test]
fn ai_tools_unknown_name_rejected_against_catalog() {
    let m = Manifest::from_json(
        r#"{
              "id": "summarize",
              "version": "0.1",
              "name": {"en": "Summarize"},
              "ai": {
                "budget": {"monthly_units": 1},
                "safety": "strict",
                "origins": ["trusted"],
                "tools": ["fs.read_text", "fs.unicorn"]
              }
            }"#,
    )
    .unwrap();
    let err = m
        .validate_tools_against_catalog(&["fs.read_text", "kv.get"])
        .unwrap_err();
    assert!(matches!(err, ManifestError::AiUnknownTool { ref name } if name == "fs.unicorn"));
}

#[test]
fn ai_tools_known_names_pass_catalog_check() {
    let m = Manifest::from_json(
        r#"{
              "id": "summarize",
              "version": "0.1",
              "name": {"en": "Summarize"},
              "ai": {
                "budget": {"monthly_units": 1},
                "safety": "strict",
                "origins": ["trusted"],
                "tools": ["fs.read_text", "kv.get"]
              }
            }"#,
    )
    .unwrap();
    assert!(m
        .validate_tools_against_catalog(&["fs.read_text", "fs.list", "kv.get"])
        .is_ok());
}

#[test]
fn manifest_without_ai_block_skips_tool_catalog_check() {
    let m = Manifest::from_json(
        r#"{
              "id": "calc",
              "version": "0.1",
              "name": {"en": "Calc"}
            }"#,
    )
    .unwrap();
    assert!(m.validate_tools_against_catalog(&[]).is_ok());
}

// -----------------------------------------------------------------
// MCP service block tests
// -----------------------------------------------------------------

#[test]
fn mcp_block_parses_with_minimal_tool() {
    let m = parse(
        r#"{
              "schema_version": 2,
              "id": "kv",
              "version": "0.1",
              "name": {"en": "KV"},
              "mcp": {
                "entry": "server.py",
                "tools": [
                  {
                    "name": "kv.list",
                    "summary": {"en": "List keys."}
                  }
                ]
              }
            }"#,
    );
    let service = m.mcp.expect("mcp block parsed");
    assert_eq!(service.entry.as_deref(), Some("server.py"));
    assert_eq!(service.transport, McpTransport::Stdio);
    assert_eq!(service.tools.len(), 1);
    assert_eq!(service.tools[0].name, "kv.list");
}

#[test]
fn mcp_first_service_bundled_access_contract() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let lock: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(repository.join("packaging/apps.lock.json")).unwrap(),
    )
    .unwrap();
    let apps = lock["apps"].as_array().unwrap();
    let mut checked = 0;
    for id in apps {
        let path = app_sources::app_dir(id.as_str().unwrap()).join("app.json");
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        if let Some(access) = value.get("mcp").and_then(|mcp| mcp.get("access")) {
            serde_json::from_value::<McpAccess>(access.clone())
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            checked += 1;
        }
    }
    assert!(checked > 0);
}

#[test]
fn mcp_first_service_parses_lifecycle_access_and_tools() {
    let manifest = parse(
        r#"{
              "schema_version": 2,
              "id": "email",
              "version": "1.0.0",
              "name": {"en": "Email"},
              "mcp": {
                "entry": "server.py",
                "lifecycle": "always-on",
                "access": {
                  "system_agent": true,
                  "external_agents": false
                },
                "tools": [
                  {
                    "name": "email.search",
                    "summary": {"en": "Search mail."},
                    "args": [{"name":"query","kind":"text","required":true}]
                  }
                ]
              }
            }"#,
    );
    assert_eq!(manifest.schema_version, Some(2));
    let service = manifest.mcp.as_ref().expect("MCP service");
    assert_eq!(service.entry.as_deref(), Some("server.py"));
    assert_eq!(service.lifecycle, McpLifecycle::AlwaysOn);
    assert!(service.access.system_agent);
    assert!(!service.access.external_agents);
    assert_eq!(service.tools[0].name, "email.search");
}

#[test]
fn mcp_first_service_uses_restrictive_caller_defaults() {
    let manifest = parse(
        r#"{
              "schema_version": 2,
              "id": "email",
              "version": "1.0.0",
              "name": {"en": "Email"},
              "mcp": {"tools":[{"name":"email.status","summary": {"en": "Status"}}]}
            }"#,
    );
    let service = manifest.mcp.as_ref().expect("MCP service");
    assert_eq!(service.lifecycle, McpLifecycle::Lazy);
    assert!(service.access.system_agent);
    assert!(!service.access.external_agents);
}

#[test]
fn mcp_first_service_requires_at_least_one_tool() {
    let error = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "email",
              "version": "1.0.0",
              "name": {"en": "Email"},
              "mcp": {"tools":[]}
            }"#,
    )
    .unwrap_err();
    assert!(matches!(error, ManifestError::McpNoTools));
}

#[test]
fn manifest_and_mcp_objects_reject_unknown_fields() {
    for body in [
        r#"{"id":"closed","version":"1","name": {"en": "Closed"},"unknown":true}"#,
        r#"{"id":"closed","version":"1","name": {"en": "Closed"},"operations":{"run":{"label": {"en": "Run"},"unknown":true}}}"#,
        r#"{"schema_version":2,"id":"closed","version":"1","name": {"en": "Closed"},"mcp":{"unknown":true,"tools":[{"name":"closed.run","summary": {"en": "Run"}}]}}"#,
        r#"{"schema_version":2,"id":"closed","version":"1","name": {"en": "Closed"},"mcp":{"tools":[{"name":"closed.run","summary": {"en": "Run"},"unknown":true}]}}"#,
    ] {
        assert!(matches!(
            Manifest::from_json(body),
            Err(ManifestError::Json(_))
        ));
    }
}

#[test]
fn mcp_tool_args_accept_cli_bindings_but_reject_invalid_values() {
    // `binding` is now accepted on an MCP tool arg as one-shot CLI metadata.
    let manifest = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "closed",
              "version": "1",
              "name": {"en": "Closed"},
              "mcp": {"tools":[{
                "name":"closed.run",
                "summary": {"en": "Run"},
                "args":[
                  {"name":"message","kind":"text","binding":"positional"},
                  {"name":"loud","kind":"bool","binding":"flag"}
                ]
              }]}
            }"#,
    )
    .expect("mcp tool args may carry CLI binding metadata");
    let tool = &manifest.mcp.as_ref().unwrap().tools[0];
    assert_eq!(tool.args[0].binding, Some(ArgBinding::Positional));
    assert_eq!(tool.args[1].binding, Some(ArgBinding::Flag));

    // An out-of-enum binding value is still rejected during deserialization.
    let error = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "closed",
              "version": "1",
              "name": {"en": "Closed"},
              "mcp": {"tools":[{
                "name":"closed.run",
                "summary": {"en": "Run"},
                "args":[{"name":"value","kind":"text","binding":"sideways"}]
              }]}
            }"#,
    )
    .unwrap_err();
    assert!(matches!(error, ManifestError::Json(_)));
}

#[test]
fn mcp_first_service_requires_schema_version_two() {
    let error = Manifest::from_json(
        r#"{
              "id": "email",
              "version": "1.0.0",
              "name": {"en": "Email"},
              "mcp": {"tools":[]}
            }"#,
    )
    .unwrap_err();
    assert!(matches!(error, ManifestError::McpSchemaVersion));
}

#[test]
fn a_removed_session_block_is_rejected() {
    let error = Manifest::from_json(
        r#"{
              "id": "kv",
              "version": "0.1",
              "name": {"en": "KV"},
              "session": {
                "entry": "server.py",
                "tools": [{"name": "kv.list", "summary": {"en": "List keys."}}]
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(error, ManifestError::RemovedSessionField));
}

#[test]
fn mcp_first_service_rejects_invalid_callers() {
    let invalid = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "email",
              "version": "1.0.0",
              "name": {"en": "Email"},
              "mcp": {
                "access": {"apps":["Bad/App"]},
                "tools":[{"name":"email.status","summary": {"en": "Status"}}]
              }
            }"#,
    )
    .unwrap_err();
    assert!(invalid.to_string().contains("unknown field `apps`"));

    let duplicate = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "email",
              "version": "1.0.0",
              "name": {"en": "Email"},
              "mcp": {
                "access": {"apps":["crm", "crm"]},
                "tools":[{"name":"email.status","summary": {"en": "Status"}}]
              }
            }"#,
    )
    .unwrap_err();
    assert!(duplicate.to_string().contains("unknown field `apps`"));

    let unknown_field = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "email",
              "version": "1.0.0",
              "name": {"en": "Email"},
              "mcp": {
                "access": {"systemAgent":false},
                "tools":[{"name":"email.status","summary": {"en": "Status"}}]
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(unknown_field, ManifestError::Json(_)));
}

#[test]
fn mcp_tool_default_entry_per_runtime() {
    assert_eq!(Runtime::Python.default_mcp_entry(), "server.py");
    assert_eq!(Runtime::Node.default_mcp_entry(), "server.js");
}

#[test]
fn mcp_tool_resolves_supplied_named_argument() {
    let m = parse(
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
                    "args": [{"name":"key","kind":"name","required":true}]
                  }
                ]
              }
            }"#,
    );
    let mut args = BTreeMap::new();
    args.insert("key".to_string(), serde_json::json!("user/jay"));
    let call = m.resolve_mcp_tool_call("kv.get", &args, &test_paths()).unwrap();
    assert_eq!(call.values["key"], "user/jay");
}


#[test]
fn mcp_effective_call_matches_one_shot_argument_semantics() {
    let manifest = parse(
        r#"{
              "schema_version": 2,
          "id":"session-parity","version":"0.1","name": {"en": "Session parity"},
          "mcp":{"tools":[{
            "name":"files.read","summary": {"en": "Read files"},
            "args":[
              {"name":"path","kind":"path","repeatable":true},
              {"name":"mode","kind":"name",
               "choices":["safe","fast"],"default":"safe"},
              {"name":"enabled","kind":"bool"}
            ]
          }]}
        }"#,
    );
    let paths = crate::caps::args::PathContext {
        home: "/home/test".into(),
        cwd: Some("/workspace".into()),
    };
    let supplied = BTreeMap::from([("path".to_string(), serde_json::json!(["a.txt", "b.txt"]))]);
    let effective = manifest
        .resolve_mcp_tool_call("files.read", &supplied, &paths)
        .unwrap();
    assert_eq!(
        effective.values["path"],
        serde_json::json!(["/workspace/a.txt", "/workspace/b.txt"])
    );
    assert_eq!(effective.values["mode"], serde_json::json!("safe"));
    assert_eq!(effective.values["enabled"], serde_json::json!(false));
    assert_eq!(effective.defaulted, ["mode"]);

    let invalid = BTreeMap::from([("mode".to_string(), serde_json::json!("unsafe"))]);
    assert!(manifest
        .resolve_mcp_tool_call("files.read", &invalid, &paths)
        .is_err());
    let undeclared = BTreeMap::from([
        ("path".to_string(), serde_json::json!(["a.txt"])),
        (
            "protocol_metadata".to_string(),
            serde_json::json!("not-an-argument"),
        ),
    ]);
    let error = manifest
        .resolve_mcp_tool_call("files.read", &undeclared, &paths)
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("unknown argument `protocol_metadata`"));
}

#[test]
fn mcp_tool_resolve_args_unknown_tool_errors() {
    let m = parse(
        r#"{
              "schema_version": 2,
              "id": "kv",
              "version": "0.1",
              "name": {"en": "KV"},
              "mcp": {
                "tools": [{"name":"kv.get","summary": {"en": "Get a value"}}]
              }
            }"#,
    );
    let err = m
        .resolve_mcp_tool_args("kv.ghost", &BTreeMap::new())
        .unwrap_err();
    assert!(matches!(err, ManifestError::McpNeedInvalid { .. }));
}

#[test]
fn mcp_tool_resolve_args_without_mcp_block_errors() {
    let m = parse(r#"{"id":"kv","version":"0","name": {"en": "KV"}}"#);
    let err = m
        .resolve_mcp_tool_args("kv.get", &BTreeMap::new())
        .unwrap_err();
    match err {
        ManifestError::McpNeedInvalid { detail, .. } => {
            assert!(detail.contains("no `mcp` block"));
        }
        other => panic!("expected McpNeedInvalid, got {other:?}"),
    }
}

#[test]
fn mcp_tool_invalid_name_rejected() {
    let err = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "kv",
              "version": "0.1",
              "name": {"en": "KV"},
              "mcp": {
                "tools": [
                  {"name": "KV.Get", "summary": {"en": "Get"}}
                ]
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(err, ManifestError::McpToolInvalidName { .. }));
}

#[test]
fn mcp_duplicate_tool_name_rejected() {
    let err = Manifest::from_json(
        r#"{
              "schema_version": 2,
              "id": "kv",
              "version": "0.1",
              "name": {"en": "KV"},
              "mcp": {
                "tools": [
                  {"name": "kv.get", "summary": {"en": "Get"}},
                  {"name": "kv.get", "summary": {"en": "Get again"}}
                ]
              }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(err, ManifestError::McpDuplicateTool { .. }));
}




#[test]
fn desktop_block_parses_with_defaults() {
    let m = parse(
        r#"{
              "id": "notes",
              "version": "0.1",
              "name": {"en": "Notes"},
              "desktop": {}
            }"#,
    );
    let d = m.desktop.expect("desktop block present");
    assert_eq!(d.exec, "--gui");
    assert!(!d.single_instance);
    assert!(!d.panel_applet);
    assert!(d.categories.is_empty());
}

#[test]
fn desktop_panel_applet_round_trips() {
    let m = parse(
        r#"{
              "id": "widget",
              "version": "0.1",
              "name": {"en": "Widget"},
              "desktop": {
                "panel_applet": true
              }
            }"#,
    );
    assert!(
        m.desktop
            .as_ref()
            .expect("desktop block present")
            .panel_applet
    );

    let json = serde_json::to_string(&m).expect("serialize manifest");
    let back = Manifest::from_json(&json).expect("parse serialized manifest");
    assert!(
        back.desktop
            .as_ref()
            .expect("desktop block present")
            .panel_applet
    );
}

#[test]
fn desktop_block_full_parses() {
    let m = parse(
        r#"{
              "id": "notes",
              "version": "0.1",
              "name": {"en": "Notes"},
              "desktop": {
                "exec": "--ui",
                "name": {"en": "My Notes"},
                "icon": "notes",
                "categories": ["Utility", "TextEditor"],
                "mime_types": ["text/markdown"],
                "single_instance": true
              }
            }"#,
    );
    let d = m.desktop.expect("desktop block present");
    assert_eq!(d.exec, "--ui");
    assert_eq!(d.name.unwrap().en_str(), "My Notes");
    assert_eq!(d.categories, vec!["Utility", "TextEditor"]);
    assert_eq!(d.mime_types, vec!["text/markdown"]);
    assert!(d.single_instance);
}

#[test]
fn desktop_rejects_category_with_separator() {
    let err = Manifest::from_json(
        r#"{
              "id": "notes",
              "version": "0.1",
              "name": {"en": "Notes"},
              "desktop": { "categories": ["Utility;Evil"] }
            }"#,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ManifestError::DesktopInvalid {
            field: "categories",
            ..
        }
    ));
}

#[test]
fn desktop_rejects_control_char_in_exec() {
    let err = Manifest::from_json(
        "{\"id\":\"notes\",\"version\":\"0.1\",\"name\":{\"en\":\"Notes\"},\
             \"desktop\":{\"exec\":\"--gui\\nExec=evil\"}}",
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ManifestError::DesktopInvalid { field: "exec", .. }
    ));
}

fn multi_gui_manifest() -> serde_json::Value {
    serde_json::json!({
        "id": "independent-workbench", "version": "1.0.0", "schema_version": 2,
        "name": {"en": "Independent workbench"}, "runtime": "binary", "entry": "bin/command",
        "permissions": ["notifications"],
        "operations": {"inspect": {"label": {"en": "Inspect"}}},
        "mcp": {"entry": "bin/service", "tools": [{
            "name": "independent-workbench.get", "summary": {"en": "Read service data"}
        }]},
        "desktop": {"entry": "bin/window", "exec": "open", "entries": {
            "applet": {"entry": "bin/widget", "exec": "open panel",
                "name": {"en": "Workbench widget", "zh-CN": "工作台组件"}, "panel_applet": true}
        }}
    })
}

#[test]
fn named_gui_entries_keep_independent_targets_and_localized_names() {
    let value = multi_gui_manifest();
    let manifest = parse(&value.to_string());
    assert_eq!(manifest.entry.as_deref(), Some("bin/command"));
    assert_eq!(manifest.mcp.as_ref().unwrap().entry.as_deref(), Some("bin/service"));
    let default = manifest.gui_entry(None).unwrap();
    assert_eq!((default.entry, default.exec), ("bin/window", "open"));
    let applet = manifest.gui_entry(Some("applet")).unwrap();
    assert_eq!((applet.entry, applet.exec), ("bin/widget", "open panel"));
    assert_eq!(applet.name, Some("applet"));
    assert!(!default.panel_applet);
    assert!(applet.panel_applet);
    assert_eq!(manifest.gui_entrypoints().unwrap(), ["bin/window", "bin/widget"]);
    let round_trip = parse(&serde_json::to_string(&manifest).unwrap());
    assert_eq!(
        serde_json::to_value(round_trip.desktop.unwrap().entries["applet"].name.clone()).unwrap(),
        value["desktop"]["entries"]["applet"]["name"]
    );

    let mut legacy = value;
    legacy["desktop"].as_object_mut().unwrap().remove("entry");
    let legacy = parse(&legacy.to_string());
    let default = legacy.gui_entry(None).unwrap();
    assert_eq!(default.entry, "bin/command");
}

#[test]
fn gui_entry_names_paths_required_fields_and_explicit_nulls_fail_closed() {
    let original = multi_gui_manifest();
    for name in ["", "Applet", "../applet", "bin/widget", "applet.name", "applet ", &"a".repeat(65)] {
        let mut value = original.clone();
        let entry = value["desktop"]["entries"].as_object_mut().unwrap().remove("applet").unwrap();
        value["desktop"]["entries"][name] = entry;
        assert!(Manifest::from_json(&value.to_string()).is_err(), "{name}");
    }
    for path in ["", "/bin/widget", "../widget", "bin/../widget", "bin\\widget", "bin//widget", "bin/./widget", "bin/widget."] {
        for field in ["entry", "entries"] {
            let mut value = original.clone();
            if field == "entry" {
                value["desktop"]["entry"] = serde_json::json!(path);
            } else {
                value["desktop"]["entries"]["applet"]["entry"] = serde_json::json!(path);
            }
            assert!(Manifest::from_json(&value.to_string()).is_err(), "{path}");
        }
    }
    for field in ["entry", "exec", "name"] {
        let mut value = original.clone();
        value["desktop"]["entries"]["applet"].as_object_mut().unwrap().remove(field);
        assert!(Manifest::from_json(&value.to_string()).is_err(), "{field}");
        let mut value = original.clone();
        value["desktop"]["entries"]["applet"][field] = serde_json::Value::Null;
        assert!(Manifest::from_json(&value.to_string()).is_err(), "{field}: null");
    }
    for field in ["entry", "entries"] {
        let mut value = original.clone();
        value["desktop"][field] = serde_json::Value::Null;
        assert!(Manifest::from_json(&value.to_string()).is_err(), "{field}");
    }
}


#[cfg(unix)]


#[test]
fn retired_permission_fields_are_rejected_on_operations_tools_and_named_guis() {
    use serde_json::json;

    for surface in ["operations", "mcp", "desktop"] {
        for field in ["needs", "optional_needs"] {
            let mut value = multi_gui_manifest();
            let entry = match surface {
                "operations" => &mut value["operations"]["inspect"],
                "mcp" => &mut value["mcp"]["tools"][0],
                _ => &mut value["desktop"]["entries"]["applet"],
            };
            entry[field] = json!([]);
            let err = Manifest::from_json(&value.to_string()).unwrap_err();
            assert!(err.to_string().contains(&format!("unknown field `{field}`")), "{surface}: {err}");
        }
    }
}

#[test]
fn public_manifest_extension_vectors_distinguish_retired_gui_needs() {
    let vectors: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"), "/../yuos-sdk/wire/v1/manifest_extensions.vectors.json",
    ))).unwrap();
    for case in vectors["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let result = Manifest::from_json(&case["manifest"].to_string());
        if matches!(name, "mcp-with-independent-gui-entries" | "mcp-with-per-gui-optional-features") {
            let error = result.unwrap_err();
            assert!(error.to_string().contains("unknown field `needs`"), "{name}: {error}");
        } else {
            result.unwrap_or_else(|error| panic!("{name}: {error}"));
        }
    }
}
