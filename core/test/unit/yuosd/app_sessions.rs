use super::*;

#[cfg(target_os = "linux")]
#[test]
fn system_desktop_request_is_fixed_and_cannot_supply_a_package() {
    let request = serde_json::json!({"operation": "--gui"});
    let valid = |params: &Value, id, kind, entry| {
        validate_system_desktop_request(params, id, kind, entry).is_ok()
    };
    assert!(valid(&request, "desktop-shell", LaunchKind::Gui, None));
    assert!(!valid(&request, "other", LaunchKind::Gui, None));
    assert!(!valid(&request, "desktop-shell", LaunchKind::Mcp, None));
    assert!(!valid(&request, "desktop-shell", LaunchKind::Gui, Some("other")));
    assert!(!valid(
        &serde_json::json!({"operation": "--gui", "package": null}),
        "desktop-shell", LaunchKind::Gui, None,
    ));
    assert!(!valid(
        &serde_json::json!({"operation": "--gui", "args": ["extra"]}),
        "desktop-shell", LaunchKind::Gui, None,
    ));
    assert!(!valid(
        &serde_json::json!({"operation": "--other"}),
        "desktop-shell", LaunchKind::Gui, None,
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn system_desktop_launch_rejects_delegated_principals() {
    let mut launcher = test_authority();
    let mut client = test_client();
    launcher.parent = Some("parent-session".into());
    assert!(!gui::system_launcher(&client, &launcher).unwrap());

    launcher.parent = None;
    client.extension_host = Some(crate::yuosd::client_identity::AuthenticatedExtensionHost {
        purpose: crate::extension_host::protocol::HostPurpose::Task,
        lease_id: "task".into(),
        authority_session_id: None,
        host_session_id: None,
        owner_uid: client.uid.unwrap(),
        extension_uid: 61_000,
        capability_generation: "a".repeat(16),
        host_pid: client.pid.unwrap(),
        host_start_time_ticks: client.start_time_ticks,
        task_session: None,
    });
    assert!(!gui::system_launcher(&client, &launcher).unwrap());
}

#[test]
fn ordinary_app_session_requires_a_verified_package_reference() {
    assert_eq!(
        required_package_ref(&serde_json::json!({})).unwrap_err(),
        "App session omitted its verified package"
    );
    assert!(required_package_ref(&serde_json::json!({"package": null})).is_err());
}

mod app_sources {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/support/app_sources.rs"
    ));
}

use crate::caps::Verb;

const FS_MANIFEST: &str = r#"{
  "id": "fs", "version": "0.1.0", "name": {"en": "Files"},
  "desktop": {
    "exec": "open", "entry": "window.py",
    "entries": {"applet": {"entry": "widget.py", "exec": "panel", "name": {"en": "Widget"}}}
  },
  "operations": {
    "read": {
      "label": {"en": "Read a file"},
      "args": [{"name": "path", "kind": "path", "required": true}]
    }
  }
}"#;

fn app_from(manifest: &str) -> App {
    let manifest = Manifest::from_json(manifest).expect("test manifest");
    let dir = std::path::PathBuf::from("/usr/lib/yuos/apps").join(&manifest.id);
    App {
        manifest,
        dir,
        provenance: Err("test fixture is not an installed package".to_string()),
    }
}

fn test_app() -> App {
    app_from(FS_MANIFEST)
}

fn args(tokens: &[&str]) -> Vec<String> {
    tokens.iter().map(|token| (*token).to_string()).collect()
}

fn home() -> std::path::PathBuf {
    std::path::PathBuf::from("/home/u")
}

fn unregistered_ceiling() -> CapSet {
    super::super::system_caps::local_launcher_ceiling(&home())
}

fn delegation(ceiling: CapSet) -> Delegation {
    Delegation {
        uid: 4242,
        grant_session: "cli-test".to_string(),
        requester: "uid:4242 pid:1 start:1".to_string(),
        ceiling,
        paths: crate::caps::args::PathContext {
            home: home(),
            cwd: Some(home()),
        },
        activity: None,
        workspace:None,
    }
}

#[cfg(unix)]
#[test]
fn root_launcher_authentication_keeps_requester_shutdown_denial() {
    use crate::test_env::TestEnvVarGuard;
    let _lock = crate::test_env::lock_env();
    let root = tempfile::tempdir().unwrap();
    let _data = TestEnvVarGuard::set("YUOS_DATA_DIR", root.path());
    let _proc = TestEnvVarGuard::set("YUOS_PROC_DATA_DIR", root.path());
    let _state = TestEnvVarGuard::set("YUOS_PROVENANCE_RUNTIME_DIR", root.path().join("runtime"));
    let uid = unsafe { libc::geteuid() };
    let pid = std::process::id();
    let session = "ordinary-root-requester";
    crate::proc::register_session(session_row(
        session, pid, None,
        CapSet::new(),
    )).unwrap();
    let client = ClientIdentity {
        uid: Some(uid), pid: Some(pid), gid: Some(unsafe { libc::getegid() }),
        execution_uid: None, start_time_ticks: crate::proc::read_start_time_ticks_pub(pid),
        attended_local: false, extension_host: None,
        app_official: None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    assert_eq!(runtime.block_on(authenticate_launcher(&client, uid, root.path().to_path_buf()))
        .unwrap().parent.as_deref(), Some(session));
    crate::provenance::runtime::mark_for_shutdown(uid, session, "withdrawn requester");
    let refused = runtime.block_on(authenticate_launcher(&client, uid, root.path().to_path_buf()))
        .unwrap_err();
    assert!(refused.contains("withdrawn requester"), "{refused}");
}

#[test]
fn daemon_operation_call_preserves_the_selected_calendar_provider() {
    let path = app_sources::app_dir("calendar").join("app.json");
    let app = app_from(&std::fs::read_to_string(path).unwrap());
    let delegation = delegation(CapSet::new());
    let (_, effective) = operation_call(&app, "today", &args(&["--provider", "local"]), &delegation)
        .expect("local provider");
    assert_eq!(effective.values["provider"], "local");
    assert!(operation_call(&app, "today", &args(&["--provider", "invalid"]), &delegation).is_err());
}

#[test]
fn published_kv_calls_resolve_explicit_and_default_patterns() {
    let path = app_sources::app_dir("kv").join("app.json");
    let app = app_from(&std::fs::read_to_string(path).unwrap());
    let delegation = delegation(CapSet::new());
    let call = |supplied: &BTreeMap<String, Value>| {
        app.manifest.resolve_mcp_tool_call("kv.list", supplied, &delegation.paths).unwrap()
    };
    let default = call(&BTreeMap::new());
    assert_eq!(default.values["pattern"], "*");
    assert_eq!(default.defaulted, ["pattern"]);
    let explicit = call(&BTreeMap::from([("pattern".into(), json!("alpha*"))]));
    assert_eq!(explicit.values["pattern"], "alpha*");
    assert!(explicit.defaulted.is_empty());
}

fn publisher_ceiling() -> Ceiling {
    Ceiling::for_tier(crate::provenance::TrustTier::Vendor)
}

#[test]
fn a_revoked_coarse_permission_does_not_remove_sandbox_defaults() {
    use crate::approvals::app_policy::set_coarse_permission;
    use crate::caps::AppPermission;

    let _lock = crate::test_env::lock_env();
    let data = tempfile::tempdir().unwrap();
    let _caps = crate::test_env::TestEnvVarGuard::set("YUOS_CAPS_DATA_DIR", data.path());
    let app = app_from(r#"{
        "id":"resource-app", "version":"1", "name":{"en":"Resource app"},
        "permissions":["network"]
    }"#);
    let delegation = delegation(CapSet::new());
    let authorize = |uid| {
        authorize_coarse_app_permissions(uid, &app, &home(), &delegation, &publisher_ceiling(), false)
            .unwrap()
    };
    let net = Cap::new(Verb::NET_DIAL, Scope::Wild);
    assert!(authorize(delegation.uid).covers(&net));
    set_coarse_permission(delegation.uid, &app.manifest.id, AppPermission::Network, false).unwrap();
    let denied = authorize(delegation.uid);
    assert!(!denied.covers(&net));
    assert!(denied.covers(&Cap::new(Verb::DATA_KV_WRITE, Scope::name("resource-app"))));
    assert!(authorize(delegation.uid + 1).covers(&net));
    set_coarse_permission(delegation.uid, &app.manifest.id, AppPermission::Network, true).unwrap();
    assert!(authorize(delegation.uid).covers(&net));
}

/// Launcher authority for a synthetic peer process.
fn authority_for(
    pid: u32,
    start_time_ticks: Option<u64>,
    parent: Option<&str>,
) -> LauncherAuthority {
    LauncherAuthority {
        pid,
        start_time_ticks,
        parent: parent.map(ToOwned::to_owned),
        direct_owner: parent.is_none(),
        caps: unregistered_ceiling(),
        tier: None,
        scope: None,
        priority: None,
        role: None,
        activity: None,
        task_session: None,
        workspace:None,
    }
}

fn session_row(session_id: &str, pid: u32, app_id: Option<&str>, caps: CapSet) -> SessionInfo {
    SessionInfo {
        session_id: session_id.to_string(),
        pid,
        command: vec!["test".to_string()],
        started_at: chrono::Utc::now().to_rfc3339(),
        stdout_path: String::new(),
        stderr_path: String::new(),
        group: Some("cron".to_string()),
        parent: None,
        workdir: None,
        exit_code: None,
        ended_at: None,
        tier: Some(Role::AgentHost.credential_tier()),
        scope: None,
        priority: None,
        caps: Some(caps),
        transient_caps: None,
        role: Some(Role::AgentHost.name().to_string()),
        app_id: app_id.map(ToOwned::to_owned),
        pending_bind: false,
        start_time_ticks: crate::proc::read_start_time_ticks_pub(pid),
        client: crate::session::SessionClient::default(),
    }
}

fn this_process() -> (u32, Option<u64>) {
    let pid = std::process::id();
    (pid, crate::proc::read_start_time_ticks_pub(pid))
}

// ---------------------------------------------------------------------------
// Unregistered-launcher policy
// ---------------------------------------------------------------------------

#[test]
fn unregistered_launcher_falls_back_to_daemon_policy_not_a_claimed_authority() {
    let (pid, ticks) = this_process();
    let authority = launcher_authority(&[], pid, ticks, &home()).expect("policy ceiling");
    assert!(authority.parent.is_none());
    assert_eq!(authority.role.as_deref(), Some(Role::Worker.name()));
    assert_eq!(authority.caps, unregistered_ceiling());
}

#[test]
fn unregistered_ceiling_excludes_machine_mutating_authority() {
    let ceiling = unregistered_ceiling();
    for verb in [
        Verb::SYS_CONFIG,
        Verb::SYS_PACKAGE,
        Verb::SYS_IDENTITY,
        Verb::SYS_SERVICE,
        Verb::SYS_STORAGE,
        Verb::SYS_MOUNT,
        Verb::SYS_SNAPSHOT,
        Verb::SYS_SECURITY,
        Verb::SYS_POWER,
        Verb::NET_FIREWALL,
        Verb::NET_MANAGE,
        Verb::DATA_BACKUP,
        Verb::SECRET_READ,
        Verb::SECRET_WRITE,
        Verb::SECRET_GRANT,
    ] {
        assert!(
            !ceiling.verbs().contains(&verb),
            "{} must never be delegated to an unregistered launcher",
            verb.as_str()
        );
        assert!(!ceiling.covers(&Cap::new(verb, Scope::Wild)));
        assert!(!ceiling.covers(&Cap::new(verb, Scope::name("**"))));
        assert!(!ceiling.covers(&Cap::new(verb, Scope::path("/**"))));
    }
}

#[test]
fn unregistered_ceiling_has_no_global_filesystem_authority() {
    let ceiling = unregistered_ceiling();
    for verb in [Verb::FS_READ, Verb::FS_META, Verb::FS_WRITE] {
        assert!(
            !ceiling.covers(&Cap::new(verb, Scope::path("/**"))),
            "{} must not be granted globally",
            verb.as_str()
        );
        assert!(!ceiling.covers(&Cap::new(verb, Scope::path("/etc/shadow"))));
        assert!(!ceiling.covers(&Cap::new(verb, Scope::Wild)));
        assert!(
            ceiling.covers(&Cap::new(verb, Scope::path("/home/u/notes.txt"))),
            "{} inside the caller's home stays available",
            verb.as_str()
        );
    }
    assert!(!ceiling.covers(&Cap::new(Verb::FS_DELETE, Scope::path("/home/u/notes.txt"))));
    assert!(!ceiling.covers(&Cap::new(Verb::FS_EXEC, Scope::path("/home/u/x.sh"))));
}

// ---------------------------------------------------------------------------
// Grant identity
// ---------------------------------------------------------------------------

#[test]
fn delegation_never_accepts_a_caller_asserted_parent_session() {
    let authority = authority_for(4242, Some(91_234), None);
    let asserted = serde_json::json!({"parent_session": "cli-victim-session"});
    let delegation = Delegation::new(&authority, 1000, &home(), &asserted).expect("delegation");
    assert_ne!(delegation.grant_session, "cli-victim-session");
    assert_eq!(
        delegation.grant_session,
        unregistered_grant_identity(1000, 4242, Some(91_234)).unwrap(),
        "the grant identity comes from the peer, not the request"
    );
}

#[test]
fn delegation_uses_the_authenticated_parent_when_one_exists() {
    let authority = authority_for(4242, Some(91_234), Some("cron-1"));
    let asserted = serde_json::json!({"parent_session": "cli-victim-session"});
    let delegation = Delegation::new(&authority, 1000, &home(), &asserted).expect("delegation");
    assert_eq!(delegation.grant_session, "cron-1");
}

#[test]
fn delegation_records_authenticated_requester_facts() {
    let authority = authority_for(4242, Some(91_234), None);
    let delegation =
        Delegation::new(&authority, 1000, &home(), &serde_json::json!({})).expect("delegation");
    assert_eq!(delegation.requester, "uid:1000 pid:4242 start:91234");
}

#[test]
fn unregistered_grant_identity_binds_to_the_exact_launcher_process() {
    let launcher = unregistered_grant_identity(1000, 4242, Some(91_234)).unwrap();
    assert_eq!(
        launcher,
        unregistered_grant_identity(1000, 4242, Some(91_234)).unwrap(),
        "the same launcher derives the same identity for filing and consuming"
    );
    for other in [
        unregistered_grant_identity(1000, 4243, Some(91_234)).unwrap(),
        unregistered_grant_identity(1000, 4242, Some(91_999)).unwrap(),
        unregistered_grant_identity(1001, 4242, Some(91_234)).unwrap(),
    ] {
        assert_ne!(
            launcher, other,
            "a different peer must derive a different identity"
        );
    }
}

#[test]
fn unregistered_grant_identity_requires_authenticated_process_facts() {
    assert!(unregistered_grant_identity(1000, 4242, None).is_err());
    let authority = authority_for(4242, None, None);
    assert!(Delegation::new(&authority, 1000, &home(), &serde_json::json!({})).is_err());
}

#[test]
fn siblings_in_one_login_share_no_launch_identity() {
    // Two `yu` processes started from the same terminal differ only in
    // pid/start time; nothing else may make their identities equal.
    let first = unregistered_grant_identity(1000, 4242, Some(91_234)).unwrap();
    let second = unregistered_grant_identity(1000, 4243, Some(91_240)).unwrap();
    assert_ne!(first, second);
}

// ---------------------------------------------------------------------------
// Launcher authority
// ---------------------------------------------------------------------------

fn home_reader_ceiling() -> CapSet {
    CapSet::from_caps([
        Cap::new(Verb::FS_READ, Scope::path("/home/u/**")),
        Cap::new(Verb::FS_META, Scope::path("/home/u/**")),
    ])
}

#[test]
fn registered_parent_row_is_the_ceiling() {
    let (pid, ticks) = this_process();
    let rows = vec![session_row("cron-1", pid, None, home_reader_ceiling())];
    let authority = launcher_authority(&rows, pid, ticks, &home()).expect("parent authority");
    assert_eq!(authority.parent.as_deref(), Some("cron-1"));
    assert!(authority
        .caps
        .covers(&Cap::new(Verb::FS_READ, Scope::path("/home/u/a.txt"))));
    assert!(
        !authority
            .caps
            .covers(&Cap::new(Verb::SYS_PACKAGE, Scope::name("vim"))),
        "the parent row, not the daemon default, bounds a bound launcher"
    );
}

#[test]
fn an_app_session_cannot_mint_further_sessions() {
    let (pid, ticks) = this_process();
    let rows = vec![session_row("app-1", pid, Some("fs"), home_reader_ceiling())];
    let error =
        launcher_authority(&rows, pid, ticks, &home()).expect_err("App launchers are rejected");
    assert!(error.contains("app-1"), "unexpected error: {error}");
}

#[test]
fn app_owned_task_hosts_and_forged_cli_helpers_cannot_orchestrate_apps() {
    let (pid, ticks) = this_process();
    for source in [
        crate::session::SessionSource::BrokerTask,
        crate::session::SessionSource::LocalCli,
        crate::session::SessionSource::ExternalMcp,
    ] {
        let mut helper = session_row("helper", pid, None, home_reader_ceiling());
        helper.parent = Some("app-owner".to_string());
        helper.client.source = source;
        helper.group = Some(crate::extension_host::protocol::EXTENSION_HOST_GROUP.to_string());
        let app = session_row("app-owner", pid + 1, Some("crm"), home_reader_ceiling());
        let rows = vec![helper, app];
        let error = launcher_authority(&rows, pid, ticks, &home()).unwrap_err();
        assert!(error.contains("app-owner"), "{error}");
    }
}

#[test]
fn launcher_ancestry_rejects_missing_parents_and_cycles() {
    let (pid, ticks) = this_process();
    let mut row = session_row("helper", pid, None, home_reader_ceiling());
    row.parent = Some("missing".to_string());
    assert!(launcher_authority(&[row.clone()], pid, ticks, &home()).is_err());
    row.parent = Some(row.session_id.clone());
    assert!(launcher_authority(&[row], pid, ticks, &home()).is_err());
}

fn leased_task_host() -> (Vec<SessionInfo>, ClientIdentity) {
    let (pid, ticks) = this_process();
    let mut task = session_row("task-session", 0, None, home_reader_ceiling());
    task.client.source = crate::session::SessionSource::BrokerTask;
    let mut host = session_row(
        "task-host",
        pid,
        None,
        CapSet::from_caps([Cap::new(Verb::FS_READ, Scope::path("/home/u/sample.csv"))]),
    );
    host.parent = Some(task.session_id.clone());
    host.group = Some(crate::extension_host::protocol::EXTENSION_HOST_GROUP.to_string());
    host.command = args(&["yuos-extension-host", "task-a"]);
    let client = ClientIdentity {
        pid: Some(pid),
        uid: Some(1000),
        gid: Some(61_000),
        execution_uid: Some(61_000),
        start_time_ticks: ticks,
        attended_local: false,
        extension_host: Some(crate::yuosd::client_identity::AuthenticatedExtensionHost {
            purpose: crate::extension_host::protocol::HostPurpose::Task,
            lease_id: "task-a".into(),
            authority_session_id: Some(task.session_id.clone()),
            host_session_id: Some(host.session_id.clone()),
            owner_uid: 1000,
            extension_uid: 61_000,
            capability_generation: "a".repeat(16),
            host_pid: pid,
            host_start_time_ticks: ticks,
            task_session: Some(Arc::new(task)),
        }),
        app_official: None,
    };
    (vec![host], client)
}

fn leased_task_call_context() -> crate::agent::tools::app_gateway::McpCallContext {
    use crate::agent::tools::app_gateway::{
        McpCallContext, McpPrincipal, McpPrincipalKind, CALL_CONTEXT_WIRE_VERSION,
    };
    McpCallContext {
        wire_version: CALL_CONTEXT_WIRE_VERSION,
        call_id: "call-task".into(),
        trace_id: "call-task".into(),
        deadline_unix_ms: Some(crate::agentd::grant::now_ms() + 60_000),
        session_id: Some("task-session".into()),
        task_id: Some("task-a".into()),
        caller: McpPrincipal {
            kind: McpPrincipalKind::SystemAgent,
            id: "task-session".into(),
            owner_uid: 1000,
        },
        assertions: Default::default(),
    }
}

#[tokio::test]
async fn leased_task_host_mcp_resolves_a_durable_caller_absent_from_proc() {
    let (rows, client) = leased_task_host();
    let (pid, ticks) = this_process();
    let launcher = launcher_authority_for_client(&rows, &client, pid, ticks, &home()).unwrap();
    assert!(launcher
        .caps
        .covers(&Cap::new(Verb::FS_READ, Scope::path("/home/u/sample.csv"),)));
    assert!(!launcher
        .caps
        .covers(&Cap::new(Verb::FS_READ, Scope::path("/home/u/other.csv"),)));
    let context = leased_task_call_context();
    context.validate().unwrap();
    validate_mcp_caller_session(&context, &launcher, rows[0].clone(), 1000, &home())
        .await
        .unwrap();
}

#[test]
fn leased_task_authority_requires_the_exact_owner_host_and_session() {
    for mismatch in 0..7 {
        let (rows, mut client) = leased_task_host();
        let (pid, ticks) = this_process();
        let mut host = client.extension_host.clone().unwrap();
        match mismatch {
            0 => client.uid = Some(2000),
            1 => client.execution_uid = Some(61_001),
            2 => host.host_pid = pid + 1,
            3 => host.host_start_time_ticks = ticks.map(|value| value + 1),
            4 => host.host_session_id = Some("another-host".into()),
            5 => {
                Arc::make_mut(host.task_session.as_mut().unwrap()).session_id =
                    "another-session".into()
            }
            6 => host.task_session = None,
            _ => unreachable!(),
        }
        client.extension_host = Some(host);
        assert!(
            launcher_authority_for_client(&rows, &client, pid, ticks, &home()).is_err(),
            "mismatch {mismatch}"
        );
    }
}

#[test]
fn leased_task_authority_preserves_app_origin_and_parent_ancestry() {
    for origin in 0..4 {
        let (mut rows, mut client) = leased_task_host();
        let (pid, ticks) = this_process();
        let task = Arc::make_mut(
            client
                .extension_host
                .as_mut()
                .unwrap()
                .task_session
                .as_mut()
                .unwrap(),
        );
        match origin {
            0 => task.client.source = crate::session::SessionSource::App,
            1 => task.app_id = Some("crm".into()),
            2 => {
                task.parent = Some("app-owner".into());
                rows.push(session_row(
                    "app-owner",
                    0,
                    Some("crm"),
                    home_reader_ceiling(),
                ));
            }
            3 => {
                task.client.source = crate::session::SessionSource::App;
                rows.push(session_row("task-session", 0, None, home_reader_ceiling()));
            }
            _ => unreachable!(),
        }
        let error = launcher_authority_for_client(&rows, &client, pid, ticks, &home()).unwrap_err();
        assert!(error.contains("cannot orchestrate"), "{error}");
    }
}

#[tokio::test]
async fn leased_task_mcp_context_cannot_select_another_task_or_caller() {
    let (rows, client) = leased_task_host();
    let (pid, ticks) = this_process();
    let launcher = launcher_authority_for_client(&rows, &client, pid, ticks, &home()).unwrap();
    for mismatch in 0..3 {
        let mut context = leased_task_call_context();
        match mismatch {
            0 => context.task_id = Some("another-task".into()),
            1 => {
                context.session_id = Some("another-session".into());
                context.caller.id = "another-session".into();
            }
            2 => {
                context.caller.kind =
                    crate::agent::tools::app_gateway::McpPrincipalKind::Cli
            }
            _ => unreachable!(),
        }
        assert!(
            validate_mcp_caller_session(&context, &launcher, rows[0].clone(), 1000, &home())
                .await
                .is_err(),
            "mismatch {mismatch}"
        );
    }
}

#[test]
fn only_the_exact_broker_registered_extension_host_may_launch_under_nonewprivs() {
    let (pid, ticks) = this_process();
    let mut host = session_row("extension-1", pid, None, home_reader_ceiling());
    host.group = Some(crate::extension_host::protocol::EXTENSION_HOST_GROUP.to_string());
    host.start_time_ticks = ticks;
    assert!(is_trusted_extension_host_launcher(
        &[host.clone()],
        pid,
        ticks
    ));

    host.group = Some("worker".to_string());
    assert!(!is_trusted_extension_host_launcher(
        &[host.clone()],
        pid,
        ticks
    ));

    host.group = Some(crate::extension_host::protocol::EXTENSION_HOST_GROUP.to_string());
    host.app_id = Some("evil".to_string());
    assert!(!is_trusted_extension_host_launcher(&[host], pid, ticks));
}

#[test]
fn stale_registry_row_does_not_authorize_a_recycled_pid() {
    let (pid, ticks) = this_process();
    let mut row = session_row("cron-1", pid, None, home_reader_ceiling());
    row.start_time_ticks = Some(row.start_time_ticks.unwrap_or_default().wrapping_add(4242));
    let authority = launcher_authority(&[row], pid, ticks, &home()).expect("policy ceiling");
    assert!(
        authority.parent.is_none(),
        "a row whose process start time no longer matches must not be adopted"
    );
}

#[test]
fn unresolvable_ancestry_fails_closed() {
    let error = nearest_registered_session(&[], u32::MAX)
        .expect_err("unresolvable ancestry must not silently mean `unregistered`");
    assert!(error.contains("ancestry"), "unexpected error: {error}");

    let error = launcher_authority(&[], u32::MAX, None, &home())
        .expect_err("the authority must fail closed too");
    assert!(error.contains("ancestry"), "unexpected error: {error}");
}

#[test]
fn clean_walk_without_a_registered_session_is_not_an_error() {
    let (pid, _) = this_process();
    assert!(nearest_registered_session(&[], pid)
        .expect("a complete walk is not a failure")
        .is_none());
}

#[test]
fn declared_parent_caps_only_narrow_the_ceiling() {
    let (pid, ticks) = this_process();
    let authority = launcher_authority(
        &[session_row("cron-1", pid, None, home_reader_ceiling())],
        pid,
        ticks,
        &home(),
    )
    .expect("parent authority");

    let widened = serde_json::json!({
        "parent_caps": serde_json::to_value(CapSet::from_caps([
            Cap::new(Verb::SYS_PACKAGE, Scope::Wild),
            Cap::new(Verb::FS_READ, Scope::path("/**")),
        ]))
        .expect("serialize caps")
    });
    let ceiling = attenuated_ceiling(&authority, &widened).expect("attenuated ceiling");
    assert!(
        !ceiling.covers(&Cap::new(Verb::SYS_PACKAGE, Scope::name("vim"))),
        "caller-declared capabilities must never widen the authenticated ceiling"
    );
    assert!(
        !ceiling.covers(&Cap::new(Verb::FS_READ, Scope::path("/etc/shadow"))),
        "caller-declared scopes must never widen the authenticated ceiling"
    );

    let narrowed = serde_json::json!({
        "parent_caps": serde_json::to_value(CapSet::from_caps([Cap::new(
            Verb::FS_META,
            Scope::path("/home/u/**")
        )]))
        .expect("serialize caps")
    });
    let ceiling = attenuated_ceiling(&authority, &narrowed).expect("attenuated ceiling");
    assert!(!ceiling.covers(&Cap::new(Verb::FS_READ, Scope::path("/home/u/a.txt"))));
    assert!(ceiling.covers(&Cap::new(Verb::FS_META, Scope::path("/home/u/a.txt"))));
}

// ---------------------------------------------------------------------------
// Manifest-selected calls and GUI entrypoints
// ---------------------------------------------------------------------------

#[test]
fn operation_call_binds_the_exact_argument_value() {
    let delegation = delegation(CapSet::new());
    let (_, call) = operation_call(&test_app(), "read", &args(&["notes.txt"]), &delegation)
        .expect("resolved path");
    assert_eq!(call.values["path"], "/home/u/notes.txt");
    assert!(call.defaulted.is_empty());
}

#[test]
fn missing_required_argument_is_refused_before_authorization() {
    let delegation = delegation(CapSet::new());
    let error = operation_call(&test_app(), "read", &[], &delegation).expect_err("path is required");
    assert!(error.message.contains("path"), "unexpected: {error}");
}

#[test]
fn unknown_operation_and_schema_probe_are_refused() {
    let delegation = delegation(CapSet::new());
    assert!(operation_call(&test_app(), "__schema__", &[], &delegation).is_err());
    assert!(operation_call(&test_app(), "nope", &[], &delegation).is_err());
}

#[test]
fn gui_launch_must_name_the_declared_desktop_entrypoint() {
    let app = test_app();
    let manifest = &app.manifest;
    let window = manifest.gui_entry_for_cli("open").unwrap().unwrap();
    assert_eq!((window.entry, window.exec), ("window.py", "open"));
    assert!(manifest.gui_entry_for_cli("read").unwrap().is_none());
    assert!(manifest.gui_entry_for_cli("--anything-else").unwrap().is_none());
    let applet = manifest.gui_entry_for_cli("--gui:applet").unwrap().unwrap();
    assert_eq!((applet.entry, applet.exec), ("widget.py", "panel"));
    assert!(manifest.gui_entry_for_cli("--gui:missing").is_err());
}

#[test]
fn a_registered_workload_cannot_select_the_direct_owner_frontend() {
    let mut launcher = test_authority();
    launcher.parent = Some("workload".into());
    launcher.direct_owner = false;
    assert!(require_owner_app_launcher(&test_client(), &launcher).is_err());
    assert!(require_owner_app_launcher(&test_client(), &test_authority()).is_ok());
    #[cfg(target_os = "linux")]
    {
        let mut client = test_client();
        let owner = test_authority();
        assert!(!allows_owner_public_egress(&client, &launcher, true));
        assert!(!allows_owner_public_egress(&client, &owner, false));
        assert!(allows_owner_public_egress(&client, &owner, true));
        client.execution_uid = Some(this_uid());
        assert!(!allows_owner_public_egress(&client, &owner, true));
    }
}

#[test]
fn app_session_tier_is_floored_at_worker() {
    assert_eq!(
        worker_floor(Some(Role::Admin.credential_tier())),
        Role::Worker.credential_tier()
    );
    assert_eq!(
        worker_floor(Some(Role::Observer.credential_tier())),
        Role::Observer.credential_tier()
    );
    assert_eq!(worker_floor(None), Role::Worker.credential_tier());
}

// ---------------------------------------------------------------------------
// Launch grants
// ---------------------------------------------------------------------------

fn test_authority() -> LauncherAuthority {
    let (pid, start_time_ticks) = this_process();
    LauncherAuthority {
        pid,
        start_time_ticks,
        parent: None,
        direct_owner: true,
        caps: home_reader_ceiling(),
        tier: None,
        scope: None,
        priority: None,
        role: None,
        activity: None,
        task_session: None,
        workspace:None,
    }
}

fn test_client() -> ClientIdentity {
    let (pid, start_time_ticks) = this_process();
    ClientIdentity {
        pid: Some(pid),
        uid: Some(this_uid()),
        gid: Some(0),
        execution_uid: None,
        start_time_ticks,
        attended_local: false,
        extension_host: None,
        app_official: None,
    }
}

#[cfg(unix)]
fn this_uid() -> u32 {
    unsafe { libc::geteuid() }
}

#[cfg(not(unix))]
fn this_uid() -> u32 {
    0
}

#[test]
fn a_launch_grant_is_bound_to_its_session_and_launcher() {
    authority::authority().clear_for_test();
    let launcher = test_authority();
    let caps = home_reader_ceiling();
    let handle = issue_launch_grant(
        "app-grant-1",
        Some("power-manager"),
        this_uid(),
        &launcher,
        &caps,
        None,
    )
    .expect("mint a launch grant");

    require_launch_grant(&test_client(), &handle, "app-grant-1", this_uid())
        .expect("the launcher resolves its own grant");
    require_launch_grant(&test_client(), &handle, "app-other", this_uid())
        .expect_err("a handle does not cover another session");

    // A same-uid sibling that stole the characters cannot use them:
    // the grant is bound to the launcher process, not to possession.
    let mut sibling = test_client();
    sibling.pid = Some(1);
    require_launch_grant(&sibling, &handle, "app-grant-1", this_uid())
        .expect_err("a sibling process cannot exercise the grant");

    // Nor can another uid.
    require_launch_grant(
        &test_client(),
        &handle,
        "app-grant-1",
        this_uid().wrapping_add(1),
    )
    .expect_err("another owner cannot exercise the grant");

    require_launch_grant(&test_client(), &"a".repeat(64), "app-grant-1", this_uid())
        .expect_err("a guessed handle resolves nothing");
    authority::authority().clear_for_test();
}

#[test]
fn a_session_grant_is_derived_from_the_launch_grant_exactly_once() {
    authority::authority().clear_for_test();
    let launcher = test_authority();
    let caps = home_reader_ceiling();
    let handle = issue_launch_grant(
        "app-grant-2",
        Some("power-manager"),
        this_uid(),
        &launcher,
        &caps,
        None,
    )
    .expect("mint a launch grant");

    issue_session_grant(
        &handle,
        "app-grant-2",
        Some("power-manager"),
        this_uid(),
        std::process::id(),
        &caps,
        None,
    )
    .expect("bind derives the session grant");

    let error = issue_session_grant(
        &handle,
        "app-grant-2",
        Some("power-manager"),
        this_uid(),
        std::process::id(),
        &caps,
        None,
    )
    .expect_err("bind is one-shot");
    assert!(error.contains("ceiling"), "unexpected: {error}");
    authority::authority().clear_for_test();
}

#[test]
fn a_session_grant_cannot_widen_the_launch_grant() {
    authority::authority().clear_for_test();
    let launcher = test_authority();
    let handle = issue_launch_grant(
        "app-grant-3",
        Some("power-manager"),
        this_uid(),
        &launcher,
        &home_reader_ceiling(),
        None,
    )
    .expect("mint a launch grant");

    let mut wider = home_reader_ceiling();
    wider.insert(Cap::new(Verb::SYS_PACKAGE, Scope::name("nano")));
    let error = issue_session_grant(
        &handle,
        "app-grant-3",
        Some("power-manager"),
        this_uid(),
        std::process::id(),
        &wider,
        None,
    )
    .expect_err("a bind cannot mint authority the launcher never had");
    assert!(error.contains("widen"), "unexpected: {error}");
    authority::authority().clear_for_test();
}

#[test]
fn a_launch_grant_for_an_unverifiable_launcher_is_refused() {
    authority::authority().clear_for_test();
    let mut launcher = test_authority();
    // A pid that cannot be read from `/proc`: without a start time
    // there is no way to detect the pid being recycled.
    launcher.pid = u32::MAX - 1;
    launcher.start_time_ticks = Some(1);
    issue_launch_grant(
        "app-grant-4",
        Some("power-manager"),
        this_uid(),
        &launcher,
        &home_reader_ceiling(),
        None,
    )
    .expect_err("an unverifiable launcher gets no grant");
    authority::authority().clear_for_test();
}

// ---------------------------------------------------------------------------
// Request parsing
// ---------------------------------------------------------------------------

#[test]
fn native_stdio_operation_does_not_require_an_mcp_service_or_a_mail_identity() {
    let app = app_from(r#"{
        "id":"independent-stdio", "version":"1", "name":{"en":"Independent stdio"},
        "operations":{"native-host":{"label":{"en":"Filter input"}, "stdin":true}}
    }"#);
    let delegation = delegation(CapSet::new());
    let (operation, call) = operation_call(&app, "native-host", &[], &delegation).unwrap();
    assert!(operation.stdin);
    assert!(call.values.is_empty());
}

#[test]
fn launch_kind_is_a_closed_set() {
    assert!(launch_kind(&serde_json::json!({"kind": "operation"})).is_ok());
    assert!(launch_kind(&serde_json::json!({"kind": "gui"})).is_ok());
    assert!(launch_kind(&serde_json::json!({"kind": "mcp"})).is_ok());
    assert!(launch_kind(&serde_json::json!({"kind": "root"})).is_err());
    assert!(launch_kind(&serde_json::json!({})).is_err());
}

#[test]
fn only_app_session_commands_are_routed_here() {
    for command in COMMANDS {
        assert!(
            crate::yuosd::routes::Command::parse(command).is_some(),
            "{command} must be a broker route"
        );
    }
    assert!(!COMMANDS.contains(&"system.package.control"));
    assert!(!COMMANDS.contains(&"task.submit"));
    assert!(Command::parse("app_session.register_native").is_none());
}

#[test]
fn argument_arrays_must_be_strings() {
    assert_eq!(
        string_array(&serde_json::json!({"args": ["a", "b"]}), "args").unwrap(),
        vec!["a".to_string(), "b".to_string()]
    );
    assert!(string_array(&serde_json::json!({}), "args")
        .unwrap()
        .is_empty());
    assert!(string_array(&serde_json::json!({"args": [1]}), "args").is_err());
    assert!(string_array(&serde_json::json!({"args": "a"}), "args").is_err());
}

// ---------------------------------------------------------------------------
// Transient capabilities, end to end
// ---------------------------------------------------------------------------
//
// Transient capabilities are the one place the daemon deliberately
// widens a running App, so the registry write and the re-derivation of
// the authority grant have to stay in step. If they can drift apart, a
// failed call leaves the registry wider than the authority — and
// `caps::require` inside the App, plus any later peer-session grant,
// would honour the leftover set.
//
// These drive the real thing: the owner-routed registry under
// `/run/yuos/caps/<uid>/proc`, real grants in the authority store, and a
// real child process for the App. Preparing that partition is a
// root-only operation by design (`storage::ensure_routed_caps_dir`
// refuses otherwise), so each test reports and skips when it is not run
// as root rather than pretending to cover the path.

const E2E_UID: u32 = 0;

fn e2e_is_root() -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn e2e_routed_registry() -> std::path::PathBuf {
    std::path::PathBuf::from("/run/yuos/caps")
        .join(E2E_UID.to_string())
        .join("proc")
        .join("registry.json")
}

struct TransientHarness {
    _lock: std::sync::MutexGuard<'static, ()>,
    _data: tempfile::TempDir,
    prev_data: Option<std::ffi::OsString>,
    children: Vec<std::process::Child>,
}

impl Drop for TransientHarness {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_file(e2e_routed_registry());
        authority::authority().clear_for_test();
        match self.prev_data.take() {
            Some(value) => std::env::set_var("YUOS_DATA_DIR", value),
            None => std::env::remove_var("YUOS_DATA_DIR"),
        }
    }
}

fn transient_harness() -> TransientHarness {
    let lock = crate::caps::test_env_lock::env_lock();
    let data = tempfile::tempdir().expect("tempdir");
    let prev_data = std::env::var_os("YUOS_DATA_DIR");
    std::env::set_var("YUOS_DATA_DIR", data.path());
    let _ = std::fs::remove_file(e2e_routed_registry());
    authority::authority().clear_for_test();
    TransientHarness {
        _lock: lock,
        _data: data,
        prev_data,
        children: Vec::new(),
    }
}

fn e2e_app_caps() -> CapSet {
    CapSet::from_caps([
        Cap::new(Verb::FS_READ, Scope::path("/root/**")),
    ])
}

fn e2e_call_caps() -> CapSet {
    // Deliberately outside the App's base set, so "did the call scope
    // survive?" is a real question rather than one the base answers.
    CapSet::from_caps([Cap::new(Verb::FS_READ, Scope::path("/srv/scratch/**"))])
}

fn e2e_client() -> ClientIdentity {
    let (pid, start_time_ticks) = this_process();
    ClientIdentity {
        pid: Some(pid),
        uid: Some(E2E_UID),
        gid: Some(0),
        execution_uid: None,
        start_time_ticks,
        attended_local: false,
        extension_host: None,
        app_official: None,
    }
}

fn e2e_row(session_id: &str, pid: u32, transient: Option<CapSet>) -> SessionInfo {
    SessionInfo {
        session_id: session_id.to_string(),
        pid,
        command: vec!["app".to_string()],
        started_at: chrono::Utc::now().to_rfc3339(),
        stdout_path: String::new(),
        stderr_path: String::new(),
        group: Some("app".to_string()),
        parent: None,
        workdir: None,
        exit_code: None,
        ended_at: None,
        tier: Some(2),
        scope: None,
        priority: None,
        caps: Some(e2e_app_caps()),
        transient_caps: transient,
        role: Some(Role::Worker.name().to_string()),
        app_id: Some("fs".to_string()),
        pending_bind: false,
        start_time_ticks: crate::proc::read_start_time_ticks_pub(pid),
        client: crate::session::SessionClient::default(),
    }
}

fn e2e_mcp_row(session_id: &str, pid: u32, transient: Option<CapSet>) -> SessionInfo {
    let mut row = e2e_row(session_id, pid, transient);
    row.group = Some("app-mcp".to_string());
    row
}

fn e2e_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

fn e2e_install_row(info: SessionInfo) {
    e2e_runtime().block_on(crate::paths::with_user_override(
        E2E_UID,
        std::path::PathBuf::from("/root"),
        async move {
            crate::proc::register_session(info).expect("register routed session");
        },
    ));
}

fn e2e_read_transient(session_id: &str) -> Option<CapSet> {
    e2e_read_row(session_id).and_then(|row| row.transient_caps)
}

fn e2e_read_row(session_id: &str) -> Option<SessionInfo> {
    let id = session_id.to_string();
    e2e_runtime().block_on(crate::paths::with_user_override(
        E2E_UID,
        std::path::PathBuf::from("/root"),
        async move { crate::proc::session_info_by_id(&id) },
    ))
}

/// Mint the launch grant a launcher holds, and the session grant a
/// bound App runs under, exactly as `register` and `bind` do.
fn e2e_install_grants(session_id: &str, child_pid: u32) -> String {
    e2e_install_grants_with_ceiling(session_id, child_pid, e2e_app_caps())
}

fn e2e_install_grants_with_ceiling(
    session_id: &str,
    child_pid: u32,
    launch_caps: CapSet,
) -> String {
    let (pid, ticks) = this_process();
    let launcher = LauncherAuthority {
        pid,
        start_time_ticks: ticks,
        parent: None,
        direct_owner: true,
        caps: launch_caps.clone(),
        tier: None,
        scope: None,
        priority: None,
        role: None,
        activity: None,
        task_session: None,
        workspace:None,
    };
    let handle = issue_launch_grant(
        session_id,
        Some("fs"),
        E2E_UID,
        &launcher,
        &launch_caps,
        None,
    )
    .expect("launch grant");
    // Present only when the App process can be identified; the rollback
    // test deliberately uses a pid that cannot.
    let _ = issue_session_grant(
        &handle,
        session_id,
        Some("fs"),
        E2E_UID,
        child_pid,
        &e2e_app_caps(),
        None,
    );
    handle
}

fn e2e_spawn_child(harness: &mut TransientHarness) -> u32 {
    let child = std::process::Command::new("sleep")
        .arg("120")
        .spawn()
        .expect("spawn child");
    let pid = child.id();
    harness.children.push(child);
    pid
}

fn e2e_set_transient(handle: &str, session_id: &str) -> Result<Value, String> {
    let state = DaemonState::new().expect("daemon state");
    e2e_runtime().block_on(set_transient(
        &state,
        json!({"session_id": session_id, "handle": handle}),
        &e2e_client(),
    ))
}

fn e2e_session_grant_is_live(session_id: &str, pid: u32) -> bool {
    authority::authority()
        .resolve_session(
            session_id,
            &authority::Presentation {
                uid: E2E_UID,
                pid,
                start_time_ticks: crate::proc::read_start_time_ticks_pub(pid),
                audience: authority::Audience::SystemService,
                route: "test",
                session_id: Some(session_id.to_string()),
            },
        )
        .is_ok()
}

fn e2e_remove_row(session_id: &str) {
    let id = session_id.to_string();
    e2e_runtime().block_on(crate::paths::with_user_override(
        E2E_UID,
        std::path::PathBuf::from("/root"),
        async move {
            crate::proc::deregister_session(&id);
        },
    ));
}

fn e2e_gateway_parent(session_id: &str, caps: CapSet) -> SessionInfo {
    let (pid, ticks) = this_process();
    SessionInfo {
        session_id: session_id.to_string(),
        pid,
        command: vec!["yu".to_string(), "agent".to_string()],
        started_at: chrono::Utc::now().to_rfc3339(),
        stdout_path: String::new(),
        stderr_path: String::new(),
        group: Some("agent".to_string()),
        parent: None,
        workdir: Some("/root".to_string()),
        exit_code: None,
        ended_at: None,
        tier: Some(Role::AgentHost.credential_tier()),
        scope: None,
        priority: None,
        caps: Some(caps),
        transient_caps: None,
        role: Some(Role::AgentHost.name().to_string()),
        app_id: None,
        pending_bind: false,
        start_time_ticks: ticks,
        client: crate::session::SessionClient::new(
            crate::session::SessionSource::LocalCli,
            false,
            true,
        ),
    }
}

#[test]
fn an_operation_session_cannot_accept_tool_call_authority() {
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let mut harness = transient_harness();
    let child = e2e_spawn_child(&mut harness);
    let session_id = "app-operation-no-transient";
    e2e_install_row(e2e_row(session_id, child, None));
    let handle = e2e_install_grants(session_id, child);

    let error =
        e2e_set_transient(&handle, session_id).expect_err("operation session must stay static");
    assert!(
        error.contains("only MCP App sessions"),
        "unexpected: {error}"
    );
    assert_eq!(e2e_read_transient(session_id), None);
}

#[tokio::test]
async fn app_service_dispatch_rejects_a_main_socket_identity() {
    let error = prepare_app_service_call(json!({}), &e2e_client())
        .await
        .expect_err("the public broker must not synthesize a task Host identity");
    assert!(
        error.message.contains("private task host"),
        "{}",
        error.message
    );
}

#[test]
fn clearing_a_call_scope_updates_registry_and_authority_together() {
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let mut harness = transient_harness();
    let child = e2e_spawn_child(&mut harness);
    let session_id = "app-e2e-clear";
    e2e_install_row(e2e_mcp_row(session_id, child, Some(e2e_call_caps())));
    let handle = e2e_install_grants(session_id, child);

    assert_eq!(e2e_read_transient(session_id), Some(e2e_call_caps()));
    e2e_set_transient(&handle, session_id).expect("clearing a call scope succeeds");

    assert_eq!(
        e2e_read_transient(session_id),
        None,
        "the registry must record the narrowed set"
    );
    assert!(
        e2e_session_grant_is_live(session_id, child),
        "the session grant is re-derived, not left revoked"
    );
    let caps = authority::authority()
        .resolve_session(
            session_id,
            &authority::Presentation {
                uid: E2E_UID,
                pid: child,
                start_time_ticks: crate::proc::read_start_time_ticks_pub(child),
                audience: authority::Audience::SystemService,
                route: "test",
                session_id: Some(session_id.to_string()),
            },
        )
        .expect("live grant")
        .caps;
    assert!(
        !caps.covers(&Cap::new(Verb::FS_READ, Scope::path("/srv/scratch/x"))),
        "a cleared call scope must not survive in the authority"
    );
}

#[test]
fn a_failed_reissue_restores_the_previous_call_scope() {
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let _harness = transient_harness();
    let session_id = "app-e2e-rollback";
    // A pid nothing can be identified from: the registry write lands,
    // and re-deriving the grant then fails.
    let dead_pid = u32::MAX - 1;
    e2e_install_row(e2e_mcp_row(session_id, dead_pid, Some(e2e_call_caps())));
    let handle = e2e_install_grants(session_id, dead_pid);

    let error = e2e_set_transient(&handle, session_id).expect_err("re-deriving the grant fails");
    assert!(
        error.contains("could not be identified"),
        "unexpected: {error}"
    );
    assert_eq!(
        e2e_read_transient(session_id),
        Some(e2e_call_caps()),
        "a route error must leave the registry exactly as it found it"
    );
    assert!(
        !e2e_session_grant_is_live(session_id, std::process::id()),
        "no authority may outlive the transient state it was derived from"
    );
}

#[test]
fn a_session_that_disappeared_is_refused_before_anything_is_written() {
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let mut harness = transient_harness();
    let child = e2e_spawn_child(&mut harness);
    let session_id = "app-e2e-gone";
    e2e_install_row(e2e_mcp_row(session_id, child, Some(e2e_call_caps())));
    let handle = e2e_install_grants(session_id, child);

    let remove = session_id.to_string();
    e2e_runtime().block_on(crate::paths::with_user_override(
        E2E_UID,
        std::path::PathBuf::from("/root"),
        async move {
            crate::proc::deregister_session(&remove);
        },
    ));

    let error = e2e_set_transient(&handle, session_id).expect_err("a missing session is refused");
    assert!(
        error.contains("App session not found"),
        "unexpected: {error}"
    );
}

#[test]
fn an_unbound_session_cannot_be_re_scoped() {
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let _harness = transient_harness();
    let session_id = "app-e2e-unbound";
    let mut pending = e2e_mcp_row(session_id, 0, Some(e2e_call_caps()));
    pending.pending_bind = true;
    e2e_install_row(pending);
    let handle = e2e_install_grants(session_id, std::process::id());

    let error = e2e_set_transient(&handle, session_id).expect_err("an unbound session is refused");
    assert!(
        error.contains("not bound to a process"),
        "unexpected: {error}"
    );
    assert_eq!(
        e2e_read_transient(session_id),
        Some(e2e_call_caps()),
        "a refusal before the write leaves the registry untouched"
    );
}

#[test]
fn a_handle_for_another_session_cannot_re_scope_this_one() {
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let mut harness = transient_harness();
    let child = e2e_spawn_child(&mut harness);
    e2e_install_row(e2e_mcp_row("app-e2e-a", child, Some(e2e_call_caps())));
    let handle = e2e_install_grants("app-e2e-a", child);
    e2e_install_row(e2e_mcp_row("app-e2e-b", child, Some(e2e_call_caps())));

    let error = e2e_set_transient(&handle, "app-e2e-b").expect_err("cross-session use is refused");
    assert!(
        error.contains("does not cover this session"),
        "unexpected: {error}"
    );
    assert_eq!(
        e2e_read_transient("app-e2e-b"),
        Some(e2e_call_caps()),
        "a refused call writes nothing"
    );
}

#[test]
fn concurrent_calls_leave_the_registry_and_the_authority_agreeing() {
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let mut harness = transient_harness();
    let child = e2e_spawn_child(&mut harness);
    let session_id = "app-e2e-race";
    e2e_install_row(e2e_mcp_row(session_id, child, Some(e2e_call_caps())));
    let handle = e2e_install_grants(session_id, child);

    let mut threads = Vec::new();
    for _ in 0..4 {
        let handle = handle.clone();
        threads.push(std::thread::spawn(move || {
            e2e_set_transient(&handle, session_id).is_ok()
        }));
    }
    let outcomes: Vec<bool> = threads
        .into_iter()
        .map(|thread| thread.join().expect("join"))
        .collect();
    assert!(
        outcomes.iter().any(|ok| *ok),
        "at least one concurrent call must succeed"
    );
    assert_eq!(
        e2e_read_transient(session_id),
        None,
        "every successful call narrows to the same state"
    );
}

#[test]
fn a_re_scope_racing_a_teardown_never_strands_a_grant() {
    // The reachable interleaving with only route entry points: one
    // caller re-scopes while another tears the session down. Without a
    // per-session serializer the row can be removed between the
    // registry swap and the grant re-derivation, leaving a live grant
    // for a session that no longer exists — authority with nothing left
    // to bound it.
    //
    // Racing threads hit that window only by luck, so the exclusion is
    // proved directly: the test holds the session's serializer and
    // asserts each route blocks on it, then releases and asserts both
    // complete and agree. A route that skipped the lock would finish
    // while the guard is still held and fail the first assertion.
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let mut harness = transient_harness();
    let child = e2e_spawn_child(&mut harness);
    let session_id = "app-e2e-teardown-race";
    e2e_install_row(e2e_mcp_row(session_id, child, Some(e2e_call_caps())));
    let handle = e2e_install_grants(session_id, child);

    let blocker = session_lock(session_id);
    let guard = e2e_runtime().block_on(async { blocker.clone().lock_owned().await });

    let rescope_handle = handle.clone();
    let rescope =
        std::thread::spawn(move || e2e_set_transient(&rescope_handle, session_id).map(|_| ()));
    let teardown_handle = handle.clone();
    let teardown = std::thread::spawn(move || {
        e2e_runtime()
            .block_on(deregister(
                json!({"session_id": session_id, "handle": teardown_handle}),
                &e2e_client(),
            ))
            .map(|_| ())
    });

    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !rescope.is_finished(),
        "a re-scope must wait for the session's transition lock"
    );
    assert!(
        !teardown.is_finished(),
        "a teardown must wait for the session's transition lock"
    );
    assert_eq!(
        e2e_read_transient(session_id),
        Some(e2e_call_caps()),
        "nothing may be written while another transition holds the session"
    );

    drop(guard);
    let rescope = rescope.join().expect("rescope");
    let teardown = teardown.join().expect("teardown");
    assert!(
        rescope.is_ok() || teardown.is_ok(),
        "one of the two transitions must land: {rescope:?} / {teardown:?}"
    );

    // Whichever order they landed in, the registry and the authority
    // must describe the same world.
    let row_exists = e2e_read_row(session_id).is_some();
    let grant_live = e2e_session_grant_is_live(session_id, child);
    assert!(
        !grant_live || row_exists,
        "a live grant outlived the session row it was derived from"
    );
    if row_exists {
        assert_eq!(
            e2e_read_transient(session_id),
            None,
            "a surviving row must not keep a call scope the grant lost"
        );
    }
}

#[test]
fn one_session_serializes_its_capability_transitions() {
    // Portable: the serializer is what makes the two halves of a
    // transition one transaction. Overlapping holders on one session
    // would be the registry/authority mismatch; blocking on *different*
    // sessions would make one App's tool call wait on another's.
    let runtime = e2e_runtime();
    runtime.block_on(async {
        let first = session_lock("serial-a");
        let held = first.lock().await;

        let same = session_lock("serial-a");
        assert!(
            same.try_lock().is_err(),
            "a second transition on the same session must wait"
        );

        let other = session_lock("serial-b");
        assert!(
            other.try_lock().is_ok(),
            "an unrelated session must not be blocked"
        );

        drop(held);
        assert!(
            session_lock("serial-a").try_lock().is_ok(),
            "the lock is released with the transition"
        );
    });

    release_session_lock("serial-a");
    release_session_lock("serial-b");
    assert!(
        !session_locks().lock().unwrap().contains_key("serial-a"),
        "a finished session leaves no entry behind"
    );
}

#[test]
fn a_serializer_someone_is_waiting_on_is_not_recycled() {
    // Dropping the entry while another caller still holds the old Arc
    // would hand the next caller a *different* mutex, and the two would
    // run concurrently on one session — the exact overlap the
    // serializer exists to prevent.
    //
    // At the point `deregister` collects the entry it holds its own
    // reference, so "idle" is the map plus that one. A second caller
    // waiting to run pushes the count above it.
    let deregistering_caller = session_lock("serial-busy");
    let a_waiting_caller = session_lock("serial-busy");
    release_session_lock("serial-busy");
    assert!(
        session_locks().lock().unwrap().contains_key("serial-busy"),
        "an entry another caller is waiting on stays put"
    );
    assert!(
        Arc::ptr_eq(&session_lock("serial-busy"), &a_waiting_caller),
        "the next caller must get the same mutex, not a fresh one"
    );

    drop(a_waiting_caller);
    release_session_lock("serial-busy");
    assert!(
        !session_locks().lock().unwrap().contains_key("serial-busy"),
        "once nobody else is waiting, the entry is collected"
    );
    drop(deregistering_caller);
}

#[test]
fn swapping_a_call_scope_returns_the_exact_previous_set() {
    // Portable: this is the primitive the transaction rolls back with,
    // and it must report what was there under the same lock that
    // replaced it, because a read-then-write could race another call.
    let _lock = crate::caps::test_env_lock::env_lock();
    let tmp = tempfile::tempdir().expect("tempdir");
    let previous_data = std::env::var_os("YUOS_DATA_DIR");
    std::env::set_var("YUOS_DATA_DIR", tmp.path());

    let session_id = format!("app-swap-{}", std::process::id());
    crate::proc::register_session(e2e_row(&session_id, std::process::id(), None))
        .expect("register");

    let first = crate::proc::swap_app_session_transient_caps(&session_id, Some(e2e_call_caps()))
        .expect("swap");
    assert_eq!(first, None, "the row started with no call scope");

    let replaced = CapSet::from_caps([Cap::new(Verb::FS_READ, Scope::path("/srv/other/**"))]);
    let second = crate::proc::swap_app_session_transient_caps(&session_id, Some(replaced.clone()))
        .expect("swap");
    assert_eq!(
        second,
        Some(e2e_call_caps()),
        "a replacement reports exactly the set it displaced"
    );

    let third = crate::proc::swap_app_session_transient_caps(&session_id, None).expect("swap");
    assert_eq!(third, Some(replaced));
    assert!(crate::proc::swap_app_session_transient_caps("app-missing", None).is_err());

    crate::proc::deregister_session(&session_id);
    match previous_data {
        Some(value) => std::env::set_var("YUOS_DATA_DIR", value),
        None => std::env::remove_var("YUOS_DATA_DIR"),
    }
}

// ---------------------------------------------------------------------------
// Relay authority
// ---------------------------------------------------------------------------

#[test]
fn unexercised_relay_withholds_success_and_private_errors_without_downgrading_unknown_effects() {
    for outcome in [
        Ok(json!({"private": "must not be released"})),
        Err(BrokerError::execution("private unchecked provider failure")),
    ] {
        let error = unexercised_relay_error(outcome);
        assert_eq!(error.kind, BrokerErrorKind::Execution);
        assert_eq!(error.message, "relayed route did not exercise its authority");
        assert!(error.data.is_none());
    }
    let mut denied = BrokerError::authorization("private policy details");
    denied.data = Some(json!({"private": true}));
    let denied = unexercised_relay_error(Err(denied));
    assert_eq!(denied.kind, BrokerErrorKind::Unauthorized);
    assert_eq!(denied.message, "relayed route was not authorized");
    assert!(denied.data.is_none());

    let mut unknown = BrokerError::indeterminate("unknown mutation outcome; do not replay");
    unknown.data = Some(json!({"request_id": "retained-root-receipt"}));
    let unknown = unexercised_relay_error(Err(unknown));
    assert_eq!(unknown.kind, BrokerErrorKind::Indeterminate);
    assert_eq!(unknown.message, "unknown mutation outcome; do not replay");
    assert_eq!(unknown.data.unwrap()["request_id"], "retained-root-receipt");
}

#[test]
fn only_session_scoped_provider_routes_may_be_relayed() {
    for command in Command::ALL.iter().copied() {
        let route = command.route();
        let allowed = route.access == Access::User
            && route.authority.subject == authority::SubjectSource::Session
            && route.authority.audience == authority::Audience::SystemService
            && command != Command::AppSessionRelay;
        match relayable_route(command) {
            Ok(resolved) => {
                assert!(allowed, "{} should not be relayable", route.name);
                assert_eq!(resolved.name, route.name);
            }
            Err(error) => {
                assert!(!allowed, "{} should be relayable: {error}", route.name);
                assert!(error.contains(route.name), "{error}");
            }
        }
    }
}

#[test]
fn the_relay_route_cannot_relay_itself() {
    let error = match relayable_route(Command::AppSessionRelay) {
        Ok(route) => panic!("{} was relayable through itself", route.name),
        Err(error) => error,
    };
    assert!(error.contains("through itself"), "{error}");
}

#[test]
fn root_peer_and_handle_routes_are_never_relayable() {
    for command in Command::ALL.iter().copied() {
        let route = command.route();
        let refusable = route.access != Access::User
            || route.authority.subject != authority::SubjectSource::Session
            || route.authority.audience != authority::Audience::SystemService;
        if refusable {
            assert!(
                relayable_route(command).is_err(),
                "{} was relayable",
                route.name
            );
        }
    }

    let make_host_client = |purpose, pid| {
        ClientIdentity::from_verified_delegation(
            pid,
            1000,
            61_001,
            1000,
            12345,
            crate::yuosd::client_identity::AuthenticatedExtensionHost {
                purpose,
                lease_id: "lease-1".into(),
                authority_session_id: Some("host-ses".into()),
                host_session_id: Some("host-ses".into()),
                owner_uid: 1000,
                extension_uid: 61_001,
                capability_generation: "gen".into(),
                host_pid: 500,
                host_start_time_ticks: Some(12345),
                task_session: None,
            },
        )
    };
    let app_service = make_host_client(crate::extension_host::protocol::HostPurpose::AppService, 500);
    assert!(relayable_route_for(Command::SystemCalendarInvitation, &app_service).is_ok());
    let task_host = make_host_client(crate::extension_host::protocol::HostPurpose::Task, 500);
    assert!(relayable_route_for(Command::SystemCalendarInvitation, &task_host).is_err());
    let wrong_pid = make_host_client(crate::extension_host::protocol::HostPurpose::AppService, 501);
    assert!(relayable_route_for(Command::SystemCalendarInvitation, &wrong_pid).is_err());
    let mut direct = ClientIdentity::unknown();
    direct.uid = Some(1000);
    direct.pid = Some(500);
    assert!(relayable_route_for(Command::SystemCalendarInvitation, &direct).is_err());
}

#[test]
fn a_relay_grant_is_bound_to_the_launcher_and_carries_no_capabilities() {
    if !e2e_is_root() {
        eprintln!("skipping: relay grant issuance needs the routed registry");
        return;
    }
    let mut harness = transient_harness();
    let session_id = "app-relay-issue";
    let child_pid = e2e_spawn_child(&mut harness);
    e2e_install_row(e2e_mcp_row(session_id, child_pid, None));
    let launch = e2e_install_grants(session_id, child_pid);

    let (launcher_pid, _) = this_process();
    let relay = issue_relay_grant(&launch, session_id, Some("fs"), E2E_UID, launcher_pid)
        .expect("relay grant");

    // Resolvable by this process, for this audience, with nothing in it.
    let view = authority::authority()
        .resolve(
            &relay,
            &authority::Presentation::new(
                E2E_UID,
                launcher_pid,
                crate::proc::read_start_time_ticks_pub(launcher_pid),
                authority::Audience::AppRelay,
                "test",
            ),
        )
        .expect("relay resolves for the launcher");
    assert_eq!(view.subject.session_id.as_deref(), Some(session_id));
    assert!(
        view.caps.is_empty(),
        "a relay grant carries no capabilities"
    );

    // Inert for another audience: it authorizes presenting, never acting.
    assert!(authority::authority()
        .resolve(
            &relay,
            &authority::Presentation::new(
                E2E_UID,
                launcher_pid,
                crate::proc::read_start_time_ticks_pub(launcher_pid),
                authority::Audience::SystemService,
                "test",
            ),
        )
        .is_err());

    // Inert in another process: a same-uid sibling or a process that
    // received the handle over a socket cannot use it.
    assert!(authority::authority()
        .resolve(
            &relay,
            &authority::Presentation::new(
                E2E_UID,
                child_pid,
                crate::proc::read_start_time_ticks_pub(child_pid),
                authority::Audience::AppRelay,
                "test",
            ),
        )
        .is_err());
}

#[test]
fn a_relayed_decision_carries_the_exact_live_session_authority() {
    if !e2e_is_root() {
        eprintln!("skipping: relayed authorization needs the routed registry");
        return;
    }
    let mut harness = transient_harness();
    let session_id = "app-relay-live";
    let child_pid = e2e_spawn_child(&mut harness);
    e2e_install_row(e2e_row(session_id, child_pid, None));
    let mut launch_caps = e2e_app_caps();
    launch_caps.extend(e2e_call_caps().iter().cloned());
    let launch = e2e_install_grants_with_ceiling(session_id, child_pid, launch_caps);
    let (launcher_pid, _) = this_process();
    let relay = issue_relay_grant(&launch, session_id, Some("fs"), E2E_UID, launcher_pid)
        .expect("relay grant");

    let route = Command::SystemAppEventPublish.route();
    let params = json!({"session": session_id});
    let decide = |handle: &str, session: &str| {
        e2e_runtime().block_on(authority::authorize_relayed(
            handle,
            session,
            route.name,
            &route.authority,
            &params,
            &e2e_client(),
        ))
    };

    // The launcher, holding the relay grant, presents the App session's
    // own authority — not its own.
    let decision = decide(&relay, session_id)
        .expect("relayed authorization")
        .expect("a session-scoped route resolves a grant");
    assert_eq!(decision.session_id(), Some(session_id));
    assert_eq!(decision.app_id(), Some("fs"));
    assert!(decision
        .caps()
        .covers(&Cap::new(Verb::FS_READ, Scope::path("/root/a.txt"))));
    // Base authority only: the call scope has not been installed.
    assert!(!decision
        .caps()
        .covers(&Cap::new(Verb::FS_READ, Scope::path("/srv/scratch/x"))));
    // And it spends against that session, not the launcher.
    let _authorized = decision
        .require(Cap::new(Verb::FS_READ, Scope::path("/root/a.txt")))
        .expect("exact capability spend");
    assert!(decision
        .require(Cap::new(Verb::FS_WRITE, Scope::path("/root/a.txt")))
        .is_err());

    // A transient call scope appears while it is installed …
    e2e_install_row(e2e_mcp_row(session_id, child_pid, Some(e2e_call_caps())));
    reissue_session_grant(
        &launch,
        session_id,
        Some("fs"),
        E2E_UID,
        child_pid,
        &{
            let mut caps = e2e_app_caps();
            caps.extend(e2e_call_caps().iter().cloned());
            caps
        },
        None,
    )
    .expect("reissue with call scope");
    let widened = decide(&relay, session_id)
        .expect("relayed authorization")
        .expect("decision");
    assert!(widened
        .caps()
        .covers(&Cap::new(Verb::FS_READ, Scope::path("/srv/scratch/x"))));

    // … and disappears the moment it is cleared.
    e2e_install_row(e2e_mcp_row(session_id, child_pid, None));
    reissue_session_grant(
        &launch,
        session_id,
        Some("fs"),
        E2E_UID,
        child_pid,
        &e2e_app_caps(),
        None,
    )
    .expect("clear call scope");
    let narrowed = decide(&relay, session_id)
        .expect("relayed authorization")
        .expect("decision");
    assert!(!narrowed
        .caps()
        .covers(&Cap::new(Verb::FS_READ, Scope::path("/srv/scratch/x"))));
}

#[test]
fn a_relay_is_refused_without_the_exact_handle_and_session() {
    if !e2e_is_root() {
        eprintln!("skipping: relayed authorization needs the routed registry");
        return;
    }
    let mut harness = transient_harness();
    let session_id = "app-relay-refuse";
    let other_id = "app-relay-other";
    let child_pid = e2e_spawn_child(&mut harness);
    let other_pid = e2e_spawn_child(&mut harness);
    e2e_install_row(e2e_row(session_id, child_pid, None));
    e2e_install_row(e2e_row(other_id, other_pid, None));
    let launch = e2e_install_grants(session_id, child_pid);
    let other_launch = e2e_install_grants(other_id, other_pid);
    let (launcher_pid, _) = this_process();
    let relay = issue_relay_grant(&launch, session_id, Some("fs"), E2E_UID, launcher_pid)
        .expect("relay grant");
    let other_relay = issue_relay_grant(&other_launch, other_id, Some("fs"), E2E_UID, launcher_pid)
        .expect("relay grant");

    let route = Command::SystemAppEventPublish.route();
    let decide = |handle: &str, session: &str| {
        let params = json!({"session": session});
        e2e_runtime().block_on(authority::authorize_relayed(
            handle,
            session,
            route.name,
            &route.authority,
            &params,
            &e2e_client(),
        ))
    };

    // No handle, a made-up handle, and a handle for a different session
    // are all refused; so is naming another session with a valid one.
    assert!(decide("", session_id).is_err());
    assert!(decide("deadbeef", session_id).is_err());
    assert!(decide(&other_relay, session_id).is_err());
    assert!(decide(&relay, other_id).is_err());

    // A revoked launch — the shape `deregister` produces — takes the
    // relay with it.
    decide(&relay, session_id).expect("relay works before teardown");
    authority::authority().revoke_session(session_id);
    crate::yuosd::authority::revoke_session(session_id);
    assert!(
        decide(&relay, session_id).is_err(),
        "a relay outlived its session"
    );
}
#[test]
fn a_relay_proof_skips_only_the_cgroup_comparison() {
    if !e2e_is_root() {
        eprintln!("skipping: relay presentation needs the routed registry");
        return;
    }
    let mut harness = transient_harness();
    let session_id = "app-relay-audience";
    let child_pid = e2e_spawn_child(&mut harness);
    e2e_install_row(e2e_row(session_id, child_pid, None));
    let launch = e2e_install_grants(session_id, child_pid);
    let (launcher_pid, _) = this_process();
    let relay = issue_relay_grant(&launch, session_id, Some("fs"), E2E_UID, launcher_pid)
        .expect("relay grant");

    // The session grant carries SystemService and Credential. A relay
    // proof lets the launcher *present* it; it does not add an audience
    // the grant never had, and it does not let another session's id
    // ride along.
    let route = Command::SystemAppEventPublish.route();
    let params = json!({"session": session_id});
    e2e_runtime()
        .block_on(authority::authorize_relayed(
            &relay,
            session_id,
            route.name,
            &route.authority,
            &params,
            &e2e_client(),
        ))
        .expect("system-service audience is inside the session grant");

    // Re-declaring the inner route in an audience the session grant
    // does not carry must fail even though the relay proof is valid and
    // the outer AppRelay filter already passed.
    static SCHEDULER_AUDIENCE: authority::RouteAuthority = authority::RouteAuthority {
        audience: authority::Audience::Scheduler,
        subject: authority::SubjectSource::Session,
        requirement: authority::route_derived,
        approval: authority::Approval::Ineligible,
        transient: authority::TransientCaps::Excluded,
    };
    let masked = e2e_runtime().block_on(authority::authorize_relayed(
        &relay,
        session_id,
        route.name,
        &SCHEDULER_AUDIENCE,
        &params,
        &e2e_client(),
    ));
    assert!(
        masked.is_err(),
        "an inner audience outside the session grant was masked by the relay"
    );

    // Presenting the relay for a session the grant does not name is
    // refused by the store's subject check, not only by the route.
    let proof_for_other = authority::authority().resolve_session(
        session_id,
        &authority::Presentation {
            uid: E2E_UID,
            pid: launcher_pid,
            start_time_ticks: crate::proc::read_start_time_ticks_pub(launcher_pid),
            audience: authority::Audience::SystemService,
            route: "test",
            session_id: Some("app-somebody-else".to_string()),
        },
    );
    assert!(
        proof_for_other.is_err(),
        "a mismatched subject was accepted"
    );
}

#[test]
fn the_outer_relay_audience_is_distinct_from_the_inner_one() {
    // The relay route is reached with AppRelay; every route it may
    // forward has its own provider audience. Collapsing the two would
    // let a relay grant act directly on a provider.
    let relay_route = Command::AppSessionRelay.route();
    assert_eq!(
        relay_route.authority.audience,
        authority::Audience::AppRelay
    );
    assert_eq!(
        relay_route.authority.subject,
        authority::SubjectSource::Handle
    );
    for command in Command::ALL.iter().copied() {
        if let Ok(route) = relayable_route(command) {
            assert_eq!(
                route.authority.audience,
                authority::Audience::SystemService,
                "{} is relayable in the wrong audience",
                route.name
            );
            assert_ne!(route.authority.audience, authority::Audience::AppRelay);
        }
    }
}
// ---------------------------------------------------------------------------
// The provenance ceiling is enforced by the daemon, not by the launcher
// ---------------------------------------------------------------------------
//
// A launcher is unprivileged local code. It applies the same ceiling
// before it builds a sandbox, but the question these tests answer is
// what happens when that copy is wrong, absent or hostile: does `yuosd`
// still refuse to *grant* a developer-trusted package anything above its
// tier? Every assertion below therefore goes through the real
// authorization funnel and the real authority store, never through
// `bridge`.

fn developer_ceiling() -> Ceiling {
    Ceiling::for_tier(crate::provenance::TrustTier::Developer)
}

const FORBIDDEN_FOR_DEVELOPER: &[(Verb, &str)] = &[
    (Verb::SYS_PACKAGE, "sys.package"),
    (Verb::SECRET_READ, "secret.read"),
    (Verb::NET_DIAL, "net.dial"),
    (Verb::PROC_SPAWN, "proc.spawn"),
    (Verb::FS_EXEC, "fs.exec"),
    (Verb::AGENT_SPAWN, "agent.spawn"),
];

fn assert_within_developer_ceiling(caps: &CapSet) {
    for cap in caps.iter() {
        assert!(
            developer_ceiling().allows_cap(cap),
            "yuosd granted `{}` to developer-trusted content",
            cap.verb.as_str()
        );
    }
    for (verb, name) in FORBIDDEN_FOR_DEVELOPER {
        assert!(
            !caps.iter().any(|cap| cap.verb == *verb),
            "`{name}` survived into a developer grant"
        );
    }
    for cap in caps.iter() {
        assert!(
            !cap.scope.is_wildcard()
                || !crate::provenance::ceiling::verb_addresses_a_resource(cap.verb),
            "a wildcard `{}` scope survived into a developer grant",
            cap.verb.as_str()
        );
    }
}

#[test]
fn a_developer_launch_grant_reaches_only_the_launch_audience() {
    authority::authority().clear_for_test();
    let launcher = test_authority();
    let caps = CapSet::from_caps([Cap::new(Verb::DATA_KV_WRITE, Scope::name("scratch"))]);
    let handle = issue_launch_grant(
        "app-dev-1",
        Some("scratch"),
        this_uid(),
        &launcher,
        &caps,
        Some(&developer_ceiling()),
    )
    .expect("mint a developer launch grant");

    // The launcher can still drive the launch lifecycle …
    require_launch_grant(&test_client(), &handle, "app-dev-1", this_uid())
        .expect("app-launch audience survives");

    // … and nothing else. These are the audiences that address a
    // privileged provider route.
    for audience in [
        authority::Audience::SystemService,
        authority::Audience::Credential,
        authority::Audience::AppRelay,
    ] {
        let error = authority::authority()
            .resolve(
                &handle,
                &authority::Presentation::new(
                    this_uid(),
                    std::process::id(),
                    this_process().1,
                    audience,
                    "test",
                ),
            )
            .expect_err("a developer grant must not reach a privileged audience");
        let _ = error;
    }
    authority::authority().clear_for_test();
}

#[test]
fn a_signed_launch_grant_still_reaches_every_audience() {
    authority::authority().clear_for_test();
    let launcher = test_authority();
    let caps = home_reader_ceiling();
    let handle = issue_launch_grant(
        "app-dev-2",
        Some("fs"),
        this_uid(),
        &launcher,
        &caps,
        Some(&publisher_ceiling()),
    )
    .expect("mint a signed launch grant");
    for audience in [
        authority::Audience::AppLaunch,
        authority::Audience::SystemService,
        authority::Audience::Credential,
        authority::Audience::AppRelay,
    ] {
        authority::authority()
            .resolve(
                &handle,
                &authority::Presentation::new(
                    this_uid(),
                    std::process::id(),
                    this_process().1,
                    audience,
                    "test",
                ),
            )
            .unwrap_or_else(|error| panic!("{} should resolve: {error}", audience.as_str()));
    }
    authority::authority().clear_for_test();
}

#[test]
fn a_developer_session_grant_addresses_no_provider_route() {
    authority::authority().clear_for_test();
    let launcher = test_authority();
    let ceiling = developer_ceiling();
    let caps = CapSet::from_caps([Cap::new(Verb::DATA_KV_WRITE, Scope::name("scratch"))]);
    let handle = issue_launch_grant(
        "app-dev-3",
        Some("scratch"),
        this_uid(),
        &launcher,
        &caps,
        Some(&ceiling),
    )
    .expect("launch grant");
    issue_session_grant(
        &handle,
        "app-dev-3",
        Some("scratch"),
        this_uid(),
        std::process::id(),
        &caps,
        Some(&ceiling),
    )
    .expect("session grant");

    // The row exists — the App is a real session — but every audience a
    // provider route is addressed by is refused.
    for audience in [
        authority::Audience::SystemService,
        authority::Audience::Credential,
        authority::Audience::AppRelay,
    ] {
        authority::authority()
            .resolve_session(
                "app-dev-3",
                &authority::Presentation {
                    uid: this_uid(),
                    pid: std::process::id(),
                    start_time_ticks: this_process().1,
                    audience,
                    route: "test",
                    session_id: Some("app-dev-3".to_string()),
                },
            )
            .expect_err("a developer session grant must reach no provider audience");
    }
    authority::authority().clear_for_test();
}

#[test]
fn a_developer_package_is_never_issued_a_relay_grant() {
    authority::authority().clear_for_test();
    let launcher = test_authority();
    let ceiling = developer_ceiling();
    let handle = issue_launch_grant(
        "app-dev-4",
        Some("scratch"),
        this_uid(),
        &launcher,
        &CapSet::new(),
        Some(&ceiling),
    )
    .expect("launch grant");

    // `bind` skips this call for developer content; if a future change
    // ever calls it anyway, the attenuation itself must refuse, because
    // the parent grant does not carry the relay audience.
    assert!(!ceiling.allows_relay());
    issue_relay_grant(
        &handle,
        "app-dev-4",
        Some("scratch"),
        this_uid(),
        std::process::id(),
    )
    .expect_err("a developer launch grant cannot be attenuated into a relay");
    authority::authority().clear_for_test();
}

#[test]
fn every_audience_is_classified_for_the_provenance_ceiling() {
    // `audience_facet` is exhaustive by construction; this pins the
    // mapping so a renamed variant cannot quietly become permissive.
    for (audience, expected) in [
        (
            authority::Audience::AppLaunch,
            crate::provenance::ceiling::Audience::AppLaunch,
        ),
        (
            authority::Audience::AppRelay,
            crate::provenance::ceiling::Audience::AppRelay,
        ),
        (
            authority::Audience::SystemService,
            crate::provenance::ceiling::Audience::SystemService,
        ),
        (
            authority::Audience::Credential,
            crate::provenance::ceiling::Audience::Credential,
        ),
        (
            authority::Audience::Scheduler,
            crate::provenance::ceiling::Audience::Scheduler,
        ),
        (
            authority::Audience::Permission,
            crate::provenance::ceiling::Audience::Permission,
        ),
        (
            authority::Audience::Transaction,
            crate::provenance::ceiling::Audience::Transaction,
        ),
        (
            authority::Audience::Context,
            crate::provenance::ceiling::Audience::Context,
        ),
        (
            authority::Audience::Notification,
            crate::provenance::ceiling::Audience::Notification,
        ),
        (
            authority::Audience::Task,
            crate::provenance::ceiling::Audience::Task,
        ),
        (
            authority::Audience::Daemon,
            crate::provenance::ceiling::Audience::Daemon,
        ),
    ] {
        assert_eq!(audience_facet(audience), expected);
        assert_eq!(audience.as_str(), expected.as_str());
    }

    // And the production filter really is a filter.
    let requested = [
        authority::Audience::AppLaunch,
        authority::Audience::SystemService,
        authority::Audience::Credential,
        authority::Audience::AppRelay,
    ];
    let developer = permitted_audiences(Some(&developer_ceiling()), &requested);
    assert!(developer.contains(authority::Audience::AppLaunch));
    for audience in [
        authority::Audience::SystemService,
        authority::Audience::Credential,
        authority::Audience::AppRelay,
    ] {
        assert!(!developer.contains(audience));
    }
    let signed = permitted_audiences(Some(&publisher_ceiling()), &requested);
    let unbounded = permitted_audiences(None, &requested);
    for audience in requested {
        assert!(signed.contains(audience));
        assert!(unbounded.contains(audience));
    }
}

// ---------------------------------------------------------------------------
// End to end, as root, through the real routes
// ---------------------------------------------------------------------------
//
// The tests above prove the funnel clamps. These prove the funnel is
// the only way in: a real dev-trusted package on disk, registered and
// bound through `register`/`bind`, with the routed registry row, the
// live authority grant and the relay handle all read back afterwards.

const E2E_DEV_MANIFEST: &str = r#"{
  "schema_version": 2,
  "id": "scratch",
  "version": "0.1.0",
  "name": {"en": "Scratch"},
  "permissions": ["network"],
  "operations": {"run": {"label": {"en": "Run"}}}
}"#;

/// Install an unsigned App under an owner developer-trust grant and
/// point the process at it. Returns the apps root, which the caller
/// keeps alive for the length of the test.
#[cfg(unix)]
fn e2e_install_dev_app(manifest: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    use crate::provenance::{sign, trust::TrustRootSpec, PackageKind, TrustStore, TrustTier};

    let root = crate::test_env::secure_scratch_dir("yuosd-dev-app");
    let apps = root.join("apps");
    let dir = apps.join("scratch");
    std::fs::create_dir_all(&dir).expect("app dir");
    std::fs::write(dir.join("app.json"), manifest).expect("manifest");
    std::fs::write(dir.join("main.py"), "print('hi')\n").expect("entrypoint");

    let body = sign::build_body(
        &dir,
        &sign::SignRequest {
            kind: PackageKind::App,
            id: "scratch".to_string(),
            version: "0.1.0".to_string(),
            manifest_schema: "developer".to_string(),
            manifest_path: "app.json".to_string(),
            entrypoints: vec!["main.py".to_string()],
            resources: vec![],
        },
    )
    .expect("build content manifest");
    let digest = crate::provenance::envelope::content_digest(&body.files);

    let dev_root = root.join("devtrust");
    std::fs::create_dir_all(&dev_root).expect("dev trust root");
    let grants = json!({
        "schema": crate::provenance::trust::DEV_TRUST_SCHEMA_V1,
        "grants": [{
            "kind": "app",
            "id": "scratch",
            "path": dir.canonicalize().expect("canonical app dir"),
            "content_digest": digest,
            "granted_at": "2026-01-01T00:00:00Z",
        }],
    });
    let grants_path = dev_root.join("grants.json");
    std::fs::write(&grants_path, serde_json::to_vec_pretty(&grants).unwrap()).expect("grants");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&grants_path, std::fs::Permissions::from_mode(0o600))
            .expect("grant mode");
    }

    let roots = vec![TrustRootSpec {
        path: dev_root,
        tier: TrustTier::Developer,
        allowed_uids: vec![crate::provenance::fsec::effective_uid()],
        domain: crate::provenance::state::TrustDomain::Owner(
            crate::provenance::fsec::effective_uid(),
        ),
    }];
    // Trust files with no recorded generation fail the domain closed,
    // so the fixture records it exactly as `yu provenance dev-trust`
    // does.
    crate::test_env::record_trust_state(&roots);
    crate::provenance::set_trust_store_for_roots(TrustStore::load_roots(&roots), roots);
    std::env::set_var("YUOS_APPS_DIR", &apps);
    (root, apps)
}

/// A registered non-App parent session for this process.
#[cfg(unix)]
fn e2e_install_parent_session(session_id: &str) {
    let (pid, ticks) = this_process();
    let caps = unregistered_ceiling();
    let info = SessionInfo {
        session_id: session_id.to_string(),
        pid,
        command: vec!["yu".to_string()],
        started_at: chrono::Utc::now().to_rfc3339(),
        stdout_path: String::new(),
        stderr_path: String::new(),
        group: Some("cli".to_string()),
        parent: None,
        workdir: None,
        exit_code: None,
        ended_at: None,
        tier: Some(1),
        scope: None,
        priority: None,
        caps: Some(caps),
        transient_caps: None,
        role: Some(Role::Automator.name().to_string()),
        app_id: None,
        pending_bind: false,
        start_time_ticks: ticks,
        client: crate::session::SessionClient::new(crate::session::SessionSource::LocalCli, false, true),
    };
    e2e_install_row(info);
}

#[cfg(unix)]
fn e2e_installed_package(app_id: &str) -> crate::provenance::runtime::PackageRef {
    let app = installed_app(app_id).expect("installed App");
    let package = app.require_verified().expect("verified App package");
    let review = crate::approvals::system_review::submit(
        E2E_UID,
        crate::approvals::system_review::ReviewKind::AppActivation,
        package,
        "isolated App authority fixture".into(),
    )
    .expect("fixture review");
    if review.state == crate::approvals::system_review::ReviewState::Pending {
        crate::approvals::system_review::decide(E2E_UID, &review.id, true, Some(package))
            .expect("fixture user decision");
    }
    crate::approvals::system_review::consume(E2E_UID, &review.id, package)
        .expect("fixture review confirmation");
    crate::provenance::runtime::PackageRef::of(package)
}

#[cfg(unix)]
#[test]
fn a_dev_trusted_app_keeps_its_ceiling_and_cannot_bypass_root_bind_custody() {
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let mut harness = transient_harness();
    let _caps =
        crate::test_env::TestEnvVarGuard::set("YUOS_CAPS_DATA_DIR", harness._data.path());
    let previous_apps = std::env::var_os("YUOS_APPS_DIR");
    let (root, _apps) = e2e_install_dev_app(E2E_DEV_MANIFEST);
    e2e_install_parent_session("cli-parent");
    let package = e2e_installed_package("scratch");

    let app = installed_app("scratch").unwrap();
    let verified = app.require_verified().unwrap();
    let review = crate::approvals::system_review::submit(
        E2E_UID,
        crate::approvals::system_review::ReviewKind::AppActivation,
        verified,
        "developer fixture".into(),
    )
    .unwrap();
    crate::approvals::system_review::decide(E2E_UID, &review.id, true, Some(verified)).unwrap();

    let result = e2e_runtime()
        .block_on(register(
            json!({
                "app_id": "scratch",
                "kind": "operation",
                "operation": "run",
                "args": [],
                "package": package,
            }),
            &e2e_client(),
        ))
        .expect("a dev-trusted App still launches");

    // 1. What the daemon told the launcher it granted.
    let granted: CapSet =
        serde_json::from_value(result["caps"].clone()).expect("yuosd reports its own grant");
    assert_eq!(result["trust_tier"], "developer");
    assert_within_developer_ceiling(&granted);
    assert!(granted.covers(&Cap::new(Verb::DATA_KV_WRITE, Scope::name("scratch"))));

    let session_id = result["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let handle = result["handle"].as_str().expect("handle").to_string();
    let launch = authority::authority()
        .resolve(
            &handle,
            &authority::Presentation::new(
                E2E_UID,
                std::process::id(),
                this_process().1,
                authority::Audience::AppLaunch,
                "test",
            ),
        )
        .expect("launch authority");
    assert_eq!(launch.caps, granted);

    // 2. What the routed registry row records — this is what
    //    `caps::require` inside the App reads.
    let row = e2e_read_row(&session_id).expect("session row");
    let row_caps = row.caps.clone().expect("row caps");
    assert_within_developer_ceiling(&row_caps);
    assert_eq!(row_caps, granted, "the row and the response must agree");

    // 3. The launch grant reaches only the launch audience.
    for audience in [
        authority::Audience::SystemService,
        authority::Audience::Credential,
        authority::Audience::AppRelay,
    ] {
        authority::authority()
            .resolve(
                &handle,
                &authority::Presentation::new(
                    E2E_UID,
                    std::process::id(),
                    this_process().1,
                    audience,
                    "test",
                ),
            )
            .expect_err("a developer launch grant must not address a provider audience");
    }

    // A package mutation closes both canonical registration and binding.
    let child = e2e_spawn_child(&mut harness);
    let fence = e2e_runtime().block_on(crate::yuosd::app_mutation::fence("scratch")).unwrap();
    let refused = e2e_runtime()
        .block_on(bind(
            json!({"session_id": session_id, "handle": handle, "pid": child}),
            &e2e_client(),
        ))
        .expect_err("a mutating App cannot bind");
    assert!(refused.contains("mutation"), "{refused}");
    let refused = e2e_runtime().block_on(register(json!({
        "app_id": "scratch", "kind": "operation", "operation": "run", "args": [], "package": package,
    }), &e2e_client())).unwrap_err();
    assert!(refused.message.contains("mutation"), "{refused:?}");
    drop(fence);

    let refused = e2e_runtime().block_on(bind(
        json!({"session_id": session_id, "handle": handle, "pid": child}), &e2e_client(),
    )).expect_err("an ordinary child without checked Root custody must not be admitted");
    assert!(refused.contains("custody_socket"), "{refused}");

    // A refused bind cannot mint provider authority even for a real child.
    for audience in [
        authority::Audience::SystemService,
        authority::Audience::Credential,
    ] {
        authority::authority()
            .resolve_session(
                &session_id,
                &authority::Presentation {
                    uid: E2E_UID,
                    pid: child,
                    start_time_ticks: crate::proc::read_start_time_ticks_pub(child),
                    audience,
                    route: "test",
                    session_id: Some(session_id.clone()),
                },
            )
            .expect_err("a developer session grant reaches no provider route");
    }

    crate::provenance::reload_trust();
    match previous_apps {
        Some(value) => std::env::set_var("YUOS_APPS_DIR", value),
        None => std::env::remove_var("YUOS_APPS_DIR"),
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_dev_trusted_app_cannot_attach_mcp_directly_from_the_cli() {
    if !e2e_is_root() {
        eprintln!("skipped: the routed capability partition can only be prepared as root");
        return;
    }
    let _harness = transient_harness();
    let previous_apps = std::env::var_os("YUOS_APPS_DIR");
    // Same package with a declared MCP entry.
    let mut manifest: Value = serde_json::from_str(E2E_DEV_MANIFEST).unwrap();
    manifest["mcp"] = json!({
        "tools": [{"name": "probe", "summary": {"en": "Exercise direct attachment"}}]
    });
    let (root, _apps) = e2e_install_dev_app(&manifest.to_string());
    e2e_install_parent_session("cli-parent-tool");
    let package = e2e_installed_package("scratch");

    let error = e2e_runtime()
        .block_on(register(
            json!({
                "app_id": "scratch",
                "kind": "mcp",
                "tool": "probe",
                "package": package,
            }),
            &e2e_client(),
        ))
        .expect_err("a CLI cannot attach an MCP server directly");
    assert!(
            error.message.contains("requires its private App service host"),
        "unexpected: {}",
        error.message
    );

    crate::provenance::reload_trust();
    match previous_apps {
        Some(value) => std::env::set_var("YUOS_APPS_DIR", value),
        None => std::env::remove_var("YUOS_APPS_DIR"),
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn the_daemon_resolves_a_dev_trusted_package_to_the_developer_ceiling() {
    // Everything up to the routed registry, without needing root: the
    // package really is verified from disk, its tier really is read
    // from the trust store, and coarse permission expansion is clamped by the
    // ceiling the daemon derived — not one a caller supplied.
    let _lock = crate::caps::test_env_lock::env_lock();
    let data = tempfile::tempdir().unwrap();
    let _data = crate::test_env::TestEnvVarGuard::set("YUOS_DATA_DIR", data.path());
    let _caps = crate::test_env::TestEnvVarGuard::set("YUOS_CAPS_DATA_DIR", data.path());
    let previous_apps = std::env::var_os("YUOS_APPS_DIR");
    let (root, _apps) = e2e_install_dev_app(E2E_DEV_MANIFEST);

    let app = installed_app("scratch").expect("a dev-trusted App is installed");
    let ceiling = app_ceiling(&app).expect("ceiling");
    assert!(ceiling.is_developer());
    assert_eq!(app.trust_label(), "developer");

    let delegation = delegation(CapSet::new());
    let granted =
        authorize_coarse_app_permissions(delegation.uid, &app, &home(), &delegation, &ceiling, false)
            .expect("authorize");
    assert_within_developer_ceiling(&granted);
    assert!(granted.covers(&Cap::new(Verb::DATA_KV_WRITE, Scope::name("scratch"))));
    assert!(!granted.covers(&Cap::new(Verb::NET_DIAL, Scope::Wild)));

    // The launch grant built from it addresses only `AppLaunch`.
    let audiences = permitted_audiences(
        Some(&ceiling),
        &[
            authority::Audience::AppLaunch,
            authority::Audience::SystemService,
            authority::Audience::Credential,
            authority::Audience::AppRelay,
        ],
    );
    assert!(audiences.contains(authority::Audience::AppLaunch));
    assert!(!audiences.contains(authority::Audience::AppRelay));
    assert!(!ceiling.allows_relay());
    assert!(!ceiling.allows_granted_path_mounts());

    // Editing the package invalidates the developer grant, so the next
    // authority derivation fails closed rather than running new bytes.
    std::fs::write(root.join("apps/scratch/main.py"), "print('tampered')\n").expect("tamper");
    crate::provenance::verify::invalidate_cache();
    let error = installed_app("scratch").expect_err("a tampered dev package is refused");
    assert!(error.contains("scratch"), "unexpected: {error}");

    crate::provenance::reload_trust();
    match previous_apps {
        Some(value) => std::env::set_var("YUOS_APPS_DIR", value),
        None => std::env::remove_var("YUOS_APPS_DIR"),
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_signed_third_party_package_receives_declared_coarse_network_permission() {
    let _lock = crate::caps::test_env_lock::env_lock();
    let approvals = tempfile::tempdir().expect("approvals dir");
    let _data = crate::test_env::TestEnvVarGuard::set("YUOS_DATA_DIR", approvals.path());
    let _caps = crate::test_env::TestEnvVarGuard::set("YUOS_CAPS_DATA_DIR", approvals.path());
    let previous_apps = std::env::var_os("YUOS_APPS_DIR");
    let root = crate::test_env::secure_scratch_dir("yuosd-signed-app");
    let apps = root.join("apps");
    let dir = apps.join("scratch");
    std::fs::create_dir_all(&dir).expect("app dir");
    std::fs::write(dir.join("app.json"), E2E_DEV_MANIFEST).expect("manifest");
    std::fs::write(dir.join("main.py"), "print('hi')\n").expect("entrypoint");
    crate::test_env::sign_test_package(&dir, crate::provenance::PackageKind::App, "scratch");
    std::env::set_var("YUOS_APPS_DIR", &apps);

    let app = installed_app("scratch").expect("a signed App is installed");
    let ceiling = app_ceiling(&app).expect("ceiling");
    assert!(!ceiling.is_developer());
    assert!(ceiling.allows_relay());

    let delegation = delegation(CapSet::new());
    let granted =
        authorize_coarse_app_permissions(delegation.uid, &app, &home(), &delegation, &ceiling, false)
            .expect("authorize");
    assert!(granted.covers(&Cap::new(Verb::NET_DIAL, Scope::Wild)));
    assert!(!granted.covers(&Cap::new(Verb::SYS_PACKAGE, Scope::name("nano"))));

    crate::provenance::reload_trust();
    match previous_apps {
        Some(value) => std::env::set_var("YUOS_APPS_DIR", value),
        None => std::env::remove_var("YUOS_APPS_DIR"),
    }
    let _ = std::fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// Relaying for a revoked package
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn a_relay_refuses_a_session_whose_package_was_revoked() {
    // The relay is the one route a sandboxed worker uses to reach a
    // privileged provider, and the session grant behind it lives for
    // `SESSION_GRANT_TTL`. Waiting for that to expire would leave
    // revoked code driving `system.*` routes for minutes, so the gate
    // runs per call.
    let _lock = crate::caps::test_env_lock::env_lock();
    let scratch = crate::test_env::secure_scratch_dir("relay-revoked");
    let _proc = crate::test_env::TestEnvVarGuard::set("YUOS_PROVENANCE_RUNTIME_DIR", &scratch);

    let session_id = "app-relay-revoked";
    let (pid, ticks) = this_process();
    let client = ClientIdentity {
        pid: Some(pid),
        uid: Some(crate::provenance::fsec::effective_uid()),
        gid: Some(0),
        execution_uid: None,
        start_time_ticks: ticks,
        attended_local: false,
        extension_host: None,
        app_official: None,
    };

    // A relay grant names an App session, so the record *should* exist.
    // Its absence means the one thing that could confirm the package is
    // still trusted is gone, and that fails closed rather than relaying.
    let missing = e2e_runtime()
        .block_on(assert_relay_package_live(&client, session_id))
        .expect_err("a relay with no running-instance record must fail closed");
    assert!(
        missing.contains("no longer trusted") && missing.contains("no running-instance record"),
        "unexpected: {missing}"
    );

    // An operator-configured MCP record is not authenticated App evidence.
    let owner = crate::provenance::fsec::effective_uid();
    crate::provenance::runtime::register_operator_mcp(owner, session_id);
    let unsupported = e2e_runtime()
        .block_on(assert_relay_package_live(&client, session_id))
        .expect_err("an operator MCP record must not become an App relay");
    assert!(unsupported.contains("supporting package evidence is missing"), "{unsupported}");

    // Once it is marked, the very next relay is refused — no grant TTL,
    // no notification, no restart.
    crate::provenance::runtime::mark_for_shutdown(
        crate::provenance::fsec::effective_uid(),
        session_id,
        "publisher key was revoked",
    );
    let error = e2e_runtime()
        .block_on(assert_relay_package_live(&client, session_id))
        .expect_err("a revoked session must not relay");
    assert!(
        error.contains("no longer trusted") && error.contains("publisher key was revoked"),
        "unexpected: {error}"
    );

    crate::provenance::runtime::deregister(crate::provenance::fsec::effective_uid(), session_id);
    let _ = std::fs::remove_dir_all(&scratch);
}

// ---------------------------------------------------------------------------
// Authenticated local CLI App-service path (`app_service.cli_call`).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cli_app_service_dispatch_rejects_an_extension_host_identity() {
    // The CLI principal is derived from the peer. A daemon-owned task Host (or
    // any Extension Host) can neither reach this route nor forge a CLI identity
    // through it, so its request is refused before any launcher authentication.
    let mut client = e2e_client();
    client.extension_host = Some(crate::yuosd::client_identity::AuthenticatedExtensionHost {
        purpose: crate::extension_host::protocol::HostPurpose::Task,
        lease_id: "task-a".to_string(),
        authority_session_id: Some("session-a".to_string()),
        host_session_id: Some("host-a".to_string()),
        owner_uid: E2E_UID,
        extension_uid: 61_000,
        capability_generation: "a".repeat(16),
        host_pid: client.pid.unwrap_or(1),
        host_start_time_ticks: client.start_time_ticks,
        task_session: None,
    });
    let error = prepare_cli_app_service_call(
        json!({ "app_id": "fs", "tool": "fs.read", "arguments": {} }),
        &client,
    )
    .await
    .expect_err("a task host must never forge a CLI principal");
    assert!(
        error.message.contains("Extension Host"),
        "{}",
        error.message
    );
}

#[test]
fn cli_principal_is_daemon_derived_and_the_context_is_exact() {
    use crate::agent::tools::app_gateway::{
        McpCallContext, McpPrincipal, McpPrincipalKind, CALL_CONTEXT_WIRE_VERSION,
    };

    // The principal id encodes only authenticated facts about the exact peer.
    assert_eq!(
        cli_principal_id(1000, 4242, Some(99)),
        "cli.uid1000.pid4242.start99"
    );
    assert_eq!(cli_principal_id(1000, 4242, None), "cli.uid1000.pid4242");

    let context = McpCallContext {
        wire_version: CALL_CONTEXT_WIRE_VERSION,
        call_id: "cli-abc".to_string(),
        trace_id: "cli-abc".to_string(),
        deadline_unix_ms: Some(crate::agentd::grant::now_ms() + 1_000),
        session_id: None,
        task_id: None,
        caller: McpPrincipal {
            kind: McpPrincipalKind::Cli,
            id: cli_principal_id(1000, 4242, Some(99)),
            owner_uid: 1000,
        },
        assertions: Default::default(),
    };
    context
        .validate()
        .expect("a daemon-derived CLI context is structurally valid");
}

#[test]
fn legacy_capability_sets_drop_app_invocation_without_dropping_other_grants() {
    let target = Cap::new(Verb::FS_READ, Scope::path("/workspace/x"));
    let mut retired = serde_json::to_value(&target).unwrap();
    retired["verb"] = json!("agent.invoke");
    assert!(serde_json::from_value::<Cap>(retired.clone()).is_err());
    assert!(Verb::parse("agent.invoke").is_none());
    let set = serde_json::from_value::<CapSet>(json!([retired, &target])).unwrap();
    assert_eq!(set, CapSet::from_caps([target]));
}
