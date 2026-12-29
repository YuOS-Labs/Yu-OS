//! App management frontends, including signed provenance rollback through Root.

use std::env;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{apps_dir, launch_app_gui, run_app_command, run_app_mcp_command};
use crate::apps::{self, installation};
use crate::cli_help::{show_app_command_schema, show_app_help, show_app_schema, show_apps};

/// Directory where freedesktop `.desktop` launchers are written at
/// `yu app install`. Overridable via `YUOS_APPLICATIONS_DIR` (used by
/// tests and per-user installs); defaults to the system location the
/// desktop shell's applibrary/launcher already scan.
fn applications_dir() -> PathBuf {
    PathBuf::from(
        env::var("YUOS_APPLICATIONS_DIR").unwrap_or_else(|_| "/usr/share/applications".into()),
    )
}

/// Dispatch to apps under the "yu app" namespace.
pub(super) fn dispatch_app(
    args: &[String],
    stdin_data: Option<Vec<u8>>,
) -> Result<Option<String>, String> {
    require_owner_frontend()?;
    #[cfg(target_os = "linux")]
    if args == ["--system-desktop"] {
        crate::bridge::gui::launch_system_desktop()?;
        return Ok(None);
    }
    if args.first().map(String::as_str) == Some("stdio") {
        return stdio_schema(&args[1..]);
    }
    let apps_dir = apps_dir();

    // "yu app" with no further args (or with --help/help) → list apps.
    if args.is_empty() || matches!(args[0].as_str(), "--help" | "-h" | "help") {
        let discovered = apps::discover(&apps_dir);
        return show_apps(&discovered);
    }

    let app_name = &args[0];

    // Special: `yu app lint [<name>]` — refuses AI-using apps that
    // import provider SDKs directly. Run before the "unknown app"
    // check so `lint` itself doesn't collide with an app name.
    if app_name == "lint" {
        let discovered = apps::discover(&apps_dir);
        let target = args.get(1).map(String::as_str);
        return lint_apps(&apps_dir, &discovered, target);
    }

    // Special: `yu app tool list [<name>]` — list session-exposed
    // tools (the strict-schema, agent-callable surface) declared by
    // each app's manifest. Lives next to `lint` so authors can audit
    // what their app advertises to the kernel agent.
    if app_name == "tool" {
        let discovered = apps::discover(&apps_dir);
        return tool_cmd(&args[1..], &discovered);
    }

    // Special: `yu app install <source>` — authenticate and review the
    // permission requests before publishing the App.
    // Lives in the `app` namespace because it is an admin operation against the
    // App layer — no AI gate involved.
    if app_name == "install" {
        return install_cmd(&args[1..]);
    }

    // Special: `yu app create <id> [--kind cli|desktop|both]` —
    // scaffold a new app directory (app.json + entry stub) so a
    // developer starts from a valid, ready-to-edit skeleton instead of
    // hand-writing the manifest. Pure file generation; no AI gate.
    if app_name == "create" {
        return create_cmd(&args[1..]);
    }

    // Special: `yu app pack <dir> [--out <file.deb>] [--arch all|amd64|arm64]` —
    // package an App directory into a `.deb` archive.
    if app_name == "pack" {
        return pack_cmd(&args[1..]);
    }

    // Special: `yu app submit <file.deb> [--repo <owner/repo>] [--dir <path>]` —
    // submit a packaged `.deb` to the Store review queue.
    if app_name == "submit" {
        return submit_cmd(&args[1..]);
    }

    // Special: `yu app dev <dir> <command> [args...]` — run a local
    // App directory during development.
    if app_name == "dev" {
        return dev_cmd(&args[1..], stdin_data);
    }

    // Resolve only the requested App directory instead of hashing every installed App.
    let target_app = apps::find(&apps_dir, app_name.as_str());

    // Also allow `yu app ./<dir> <command> [args...]` directly when the first
    // argument is a path to an App directory containing `app.json`.
    if target_app.is_none()
        && (app_name.starts_with("./")
            || app_name.starts_with("../")
            || app_name.contains('/')
            || app_name.contains('\\'))
        && Path::new(app_name).join("app.json").is_file()
    {
        return dev_cmd(args, stdin_data);
    }

    // Check if it's a known app
    let Some(app) = target_app else {
        if let Some(error) = apps::manifest_error(&apps_dir, app_name) {
            return Err(error);
        }
        let discovered = apps::discover(&apps_dir);
        let names: Vec<&String> = discovered.keys().collect();
        return Err(format!("unknown app: {app_name}. installed: {names:?}"));
    };
    let app = &app;

    // "yu app <name>" / "yu app <name> --help|-h|help" → show app help.
    if args.len() == 1 || (args.len() == 2 && matches!(args[1].as_str(), "--help" | "-h" | "help"))
    {
        return show_app_help(app_name, app);
    }

    // yu app <name> --schema → show all command schemas for this app
    if args.len() == 2 && args[1] == "--schema" {
        return show_app_schema(app_name, app);
    }

    // GUI selection consumes exactly one token; all following argv is literal.
    if let Some(selected) = app.manifest.gui_entry_for_cli(&args[1])? {
        if tell_if_damaged(app) {
            return Err(app.quarantine_reason().unwrap_or_default().to_string());
        }
        require_runnable(app)?;
        return launch_app_gui(app_name, selected.name, selected.exec, &args[2..], app);
    }

    let command = &args[1];
    let cmd_args: Vec<String> = args[2..].to_vec();

    // Only the option region may request schema. After `--`, the same token
    // is ordinary App data and must reach the manifest binder unchanged.
    // Schema introspection reads the manifest only and never runs App
    // code, so a quarantined App can still describe itself.
    if schema_requested(&cmd_args) {
        return show_app_command_schema(app_name, command, app);
    }

    // Select by declaration before execution. Ordinary operations retain
    // precedence, except the installed Mail product's mailbox commands, which
    // must execute in its Root App service Host.
    if command_uses_service(app, command) {
        // Reject an ambiguous or non-matching command before launch.
        apps::mcp_tool_for_command(&app.manifest, command)?;
        require_runnable(app)?;
        return run_app_mcp_command(app_name, command, &cmd_args, app, stdin_data);
    }

    // Validate command exists
    if !app.manifest.operations.contains_key(command.as_str()) {
        let valid: Vec<&String> = app.manifest.operations.keys().collect();
        return Err(format!(
            "unknown command: yu app {app_name} {command}. available: {valid:?}"
        ));
    }

    require_runnable(app)?;
    run_app_command(app_name, command, &cmd_args, app, stdin_data)
}

pub(super) fn command_uses_service(app: &apps::App, command: &str) -> bool {
    apps::command_uses_mcp_cli(&app.manifest, command)
}

pub(super) fn stdio_uses_process_streams(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some("app")
        || args.get(1).map(String::as_str) != Some("stdio")
    {
        return false;
    }
    let tail = &args[2..];
    !tail.is_empty()
        && !(tail.len() == 1 && matches!(tail[0].as_str(), "--help" | "-h" | "help" | "--schema"))
        && !(tail.len() >= 2 && schema_requested(&tail[2..]))
}

fn stdio_schema(args: &[String]) -> Result<Option<String>, String> {
    if args.is_empty()
        || (args.len() == 1 && matches!(args[0].as_str(), "--help" | "-h" | "help" | "--schema"))
    {
        return crate::cli_help::show_command_schema("app", "stdio");
    }
    if args.len() >= 2 && schema_requested(&args[2..]) {
        let app = apps::find_verified_fresh(&apps_dir(), &args[0])?;
        let operation = app
            .manifest
            .operations
            .get(&args[1])
            .ok_or_else(|| format!("App `{}` has no operation `{}`", args[0], args[1]))?;
        if !operation.stdin {
            return Err(format!(
                "App operation `{}` does not declare stdin input",
                args[1]
            ));
        }
        let mut schema = apps::operation_schema(operation);
        schema["command"] = json!(format!("yu app stdio {} {}", args[0], args[1]));
        schema["model_callable"] = json!(false);
        schema["output_format"] = json!("opaque");
        schema["entry"] = json!(app
            .manifest
            .entry
            .as_deref()
            .unwrap_or_else(|| app.manifest.runtime.default_entry()));
        return Ok(Some(schema.to_string()));
    }
    Err("opaque App stdio requires the standalone `yu app stdio` process frontend".into())
}

pub(super) fn run_stdio(args: &[String]) -> Result<(), String> {
    require_owner_frontend()?;
    let (Some(app_id), Some(operation)) = (args.first(), args.get(1)) else {
        return Err("usage: yu app stdio <id> <operation> [args...]".into());
    };
    let app = apps::find_verified_fresh(&apps_dir(), app_id)?;
    require_runnable(&app)?;
    let launch = crate::bridge::AppLaunch::new(std::sync::Arc::clone(app.require_verified()?))?;
    let started = std::time::Instant::now();
    let result = crate::bridge::run_app_stdio(
        &launch,
        operation,
        &args[2..],
        &super::data_dir(),
        &apps_dir().to_string_lossy(),
    );
    crate::audit::log_entry(
        &super::audit_path(),
        app_id,
        operation,
        &args[2..],
        started,
        if result.is_ok() { "ok" } else { "error" },
        result.as_ref().err().map(String::as_str),
    );
    result
}

pub(super) fn require_owner_frontend() -> Result<(), String> {
    if !apps::direct_owner_frontend() {
        return Err("The App CLI is only available to the direct owner frontend".to_string());
    }
    Ok(())
}

/// Refuse to run a quarantined App, and re-assert the verified snapshot
/// immediately before dispatch so a package replaced between discovery
/// and launch is caught.
pub(super) fn require_runnable(app: &apps::App) -> Result<(), String> {
    let verified = app.require_verified()?;
    verified
        .assert_current(&crate::provenance::trust_store())
        .map_err(|e| {
            crate::errors::error(
                e.code(),
                &format!(
                    "App `{}` changed after verification and will not be launched: {e}",
                    app.manifest.id
                ),
            )
            .to_string()
        })?;
    crate::provenance::audit("provenance.app_launch", verified.audit_facts());
    Ok(())
}

/// Whether a signed App no longer matches its signature. The desktop tells the owner.
pub(super) fn tell_if_damaged(app: &apps::App) -> bool {
    use crate::provenance::envelope::ENVELOPE_FILE;

    if app.is_verified() || !app.dir.join(ENVELOPE_FILE).is_file() {
        return false;
    }
    #[cfg(target_os = "linux")]
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        use crate::i18n::{system_language, Locale};
        use std::io::Write;

        let id = app.manifest.id.as_str();
        let language = system_language()
            .and_then(|language| Locale::parse(&language))
            .unwrap_or(Locale::En);
        let message = json!({
            "event": "app_damaged",
            "app": id,
            "name": app.manifest.name.get(language),
            "in_store": !apps::store::SYSTEM_APPS.contains(&id),
        });
        // Without a desktop there is only the error on the command line.
        let _ = std::os::unix::net::UnixStream::connect(
            Path::new(&runtime).join("yuos-anr-dialog.sock"),
        )
        .and_then(|mut shell| writeln!(shell, "{message}"));
    }
    true
}

pub(super) fn schema_requested(args: &[String]) -> bool {
    args.iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--schema")
}

/// `yu app lint [<name>]` — refuse apps that smuggle in AI SDKs.
///
/// Apps are required to route every model call through the kernel's
/// `yu ai chat --app <id>` gate (via `yuos-sdk/python/src/yuos_sdk/ai.py`). Importing
/// `openai`, `anthropic`, or `google.generativeai` directly would
/// bypass budget, safety, and audit — so the linter looks for those
/// imports in every `*.py` file under each app's directory and reports
/// the offenders.
fn lint_apps(
    apps_dir: &Path,
    discovered: &std::collections::BTreeMap<String, apps::App>,
    target: Option<&str>,
) -> Result<Option<String>, String> {
    let mut results = Vec::new();
    let mut any_violation = false;

    let apps_to_check: Vec<&apps::App> = match target {
        Some(name) => match discovered.get(name) {
            Some(a) => vec![a],
            None => {
                if let Some(error) = apps::manifest_error(apps_dir, name) {
                    return Err(error);
                }
                let names: Vec<&String> = discovered.keys().collect();
                return Err(format!("unknown app: {name}. installed: {names:?}"));
            }
        },
        None => discovered.values().collect(),
    };

    for app in apps_to_check {
        let violations = apps::lint::app_lint_violations(app);
        if !violations.is_empty() {
            any_violation = true;
        }
        results.push(json!({
            "app": app.manifest.id,
            "ok": violations.is_empty(),
            "violations": violations,
        }));
    }

    Ok(Some(
        json!({
            "results": results,
            "ok": !any_violation,
            "hint": if any_violation {
                "Lint failed. Apps must (a) route AI calls through `yuos_sdk.ai` (not direct provider SDKs) \
                 and (b) ship every package-relative file referenced by their `mcp.entry` so the kernel agent can spawn \
                 the MCP server. Run `yu app tool list <app>` to inspect the declared tool surface."
            } else {
                "All apps route their AI calls through the kernel gate and ship every declared MCP entry."
            },
        })
        .to_string(),
    ))
}

/// `yu app tool <sub>` — discovery surface for App-defined MCP
/// tools (the strict-schema, agent-callable surface declared in each
/// manifest's `mcp` block).
///
/// Currently supports:
/// * `yu app tool list` — every MCP tool across every installed app.
/// * `yu app tool list <app>` — the tools one app exposes.
///
/// The CLI just prints what the manifest claims; it does *not* spawn
/// the App MCP server (that happens inside the agent on first call).
fn tool_cmd(
    args: &[String],
    discovered: &std::collections::BTreeMap<String, apps::App>,
) -> Result<Option<String>, String> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "list" => {
            let target = args.get(1).map(String::as_str);
            let apps_to_show: Vec<&apps::App> = match target {
                Some(name) => match discovered.get(name) {
                    Some(a) => vec![a],
                    None => {
                        let names: Vec<&String> = discovered.keys().collect();
                        return Err(format!("unknown app: {name}. installed: {names:?}"));
                    }
                },
                None => discovered.values().collect(),
            };

            let mut apps_json: Vec<Value> = Vec::new();
            for app in apps_to_show {
                let tools_json: Vec<Value> = app
                    .manifest
                    .mcp
                    .as_ref()
                    .map(|s| {
                        s.tools
                            .iter()
                            .map(|t| {
                                json!({
                                    "name": t.name,
                                    "summary": t.summary.en_str(),
                                    "args": t.args.iter().map(|a| json!({
                                        "name": a.name,
                                        "kind": format!("{:?}", a.kind).to_lowercase(),
                                        "required": a.required,
                                    })).collect::<Vec<_>>(),
                                    "verbs": app.manifest.permissions.iter()
                                        .map(|p| p.as_str())
                                        .collect::<Vec<_>>(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                apps_json.push(json!({
                    "app": app.manifest.id,
                    "has_mcp": app.manifest.mcp.is_some(),
                    "tools": tools_json,
                }));
            }
            Ok(Some(json!({"apps": apps_json}).to_string()))
        }
        "--help" | "-h" | "help" => Ok(Some(
            "yu app tool list [<app>]  list mcp-exposed tools".to_string(),
        )),
        other => Err(format!(
            "unknown subcommand: yu app tool {other}. try: yu app tool list [<app>]"
        )),
    }
}

/// `yu app install <source-dir> [--review] [--yes] [--force]`
/// `yu app install --recover <app-id>` checks a recorded outcome without publication.
///
/// Reviews a signed App and asks Root to publish under its configured App root.
///
/// Validation:
///   * `<source>/app.json` must parse via `Manifest::from_json` — same
///     rules every existing App goes through at discover/launch time.
///   * The manifest's `id` is the install destination dir name. If the
///     source's parent dir name differs, that's fine — the manifest is
///     authoritative.
///
/// Disk layout:
///   * The destination derives from the daemon App root and verified ID,
///     retaining an existing normalized nested layout. A different CLI-local
///     App root is refused. If the source already
///     resolves to that exact path (the in-tree dev workflow where
///     someone runs `yu app install apps/<id>` against the bundled
///     tree), the copy step is skipped and only validation +
///     review and checked retirement run.
///   * Otherwise the source is copied to a hidden sibling staging
///     directory, linted and fsynced there, then renamed into place.
///   * If the destination already exists and `--force` was not passed,
///     the install fails with a helpful message rather than silently
///     overwriting an existing App.
///   * Forced replacement retains the old tree under a hidden sibling
///     backup until the staged tree has been published. A failed
///     publish restores the backup.
///
/// Permission disclosure happens after verification and before publication,
/// including for replacement installs.
/// `--review` returns the authenticated request without installing anything.
/// `--yes` can use existing OS confirmation, never replace first review.
/// Publication requires the authenticated Root broker.
/// Developer installation is blocked until quarantined Root publication exists.
pub(super) fn install_cmd(args: &[String]) -> Result<Option<String>, String> {
    if args.iter().any(|arg| arg == "--recover") {
        return recover_directory(args);
    }
    install_cmd_with_publisher(args, &mut publish_directory)
}

type InstallPublisher<'a> = dyn FnMut(
    &installation::DirectoryInstall,
    &Path,
    &Path,
    bool,
    bool,
) -> Result<installation::DirectoryPublication, String> + 'a;

fn require_directory_root() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if unsafe { libc::getuid() } != 0 || unsafe { libc::geteuid() } != 0 {
        return Err("Global App directory installation requires Root; --review remains nonmutating".into());
    }
    Ok(())
}

fn request_directory(params: Value, app_id: &str) -> Result<installation::DirectoryPublication, String> {
    let response = crate::yuosd::client::request_blocking(
        crate::yuosd::config::socket_path(),
        crate::yuosd::protocol::Request::build(
            crate::yuosd::routes::Command::AppDirectoryInstall,
            params,
        ),
    ).map_err(|error| {
        if error.may_have_dispatched() {
            format!("Root directory installation outcome is unknown: {error}; check with `yu app install --recover {app_id}`, never replay publication")
        } else {
            format!("Root directory installation service is unavailable: {error}")
        }
    })?;
    if !response.ok {
        let error = response.error.ok_or("Root directory installation returned no error detail")?;
        return Err(crate::errors::error_with_details(
            &error.code, &error.message, error.data.unwrap_or(Value::Null),
        ).to_string());
    }
    serde_json::from_value(
        response.result.ok_or_else(|| format!("Root directory installation returned no result; check with `yu app install --recover {app_id}`"))?,
    ).map_err(|error| format!("invalid Root directory installation response: {error}; check with `yu app install --recover {app_id}`"))
}

fn recover_directory(args: &[String]) -> Result<Option<String>, String> {
    if args.len() != 2 || args[0] != "--recover" || args[1].starts_with("--") {
        return Err("usage: yu app install --recover <app-id> (read-only outcome check)".into());
    }
    require_directory_root()?;
    let app_id = &args[1];
    let root = std::path::absolute(apps_dir()).map_err(|error| format!("resolve CLI App root: {error}"))?;
    let published = request_directory(json!({
        "action": "recover", "app_id": app_id, "expected_apps_root": root,
    }), app_id)?;
    if published.manifest.id != *app_id {
        return Err("Root outcome check returned another App identity".into());
    }
    Ok(Some(json!({
        "app": app_id, "installed": true, "recovered": true, "copied": false,
        "dest": published.destination, "provenance": published.provenance,
        "system_review_id": published.review_id, "permissions_granted": false,
    }).to_string()))
}

fn publish_directory(
    install: &installation::DirectoryInstall,
    source: &Path,
    local_root: &Path,
    force: bool,
    auto_yes: bool,
) -> Result<installation::DirectoryPublication, String> {
    require_directory_root()?;
    let app = install.preview()?;
    publish_confirmed_directory(&app, source, local_root, force, auto_yes, None)
}

fn publish_confirmed_directory(
    app: &apps::App,
    source: &Path,
    local_root: &Path,
    force: bool,
    auto_yes: bool,
    expected_installed_destination: Option<&Path>,
) -> Result<installation::DirectoryPublication, String> {
    require_directory_root()?;
    let verified = app.require_verified()?;
    if !matches!(verified.source(), crate::provenance::verify::TrustSource::Publisher { .. }) {
        return Err("Root directory publication currently requires a publisher-signed App".into());
    }
    let expected = crate::provenance::runtime::PackageRef::of(verified);
    let (_, review_id) = super::system_review::confirm_install(app, source, auto_yes)?;
    let source = source.canonicalize().map_err(|error| format!("resolve App source: {error}"))?;
    let local_root = std::path::absolute(local_root)
        .map_err(|error| format!("resolve CLI App root: {error}"))?;
    let mut params = json!({
        "action": "publish", "source": source, "expected_apps_root": local_root,
        "expected_package": expected, "review_id": review_id, "force": force,
    });
    if let Some(destination) = expected_installed_destination {
        params["expected_installed_destination"] = json!(destination);
    }
    let published = request_directory(params, &app.manifest.id)?;
    if published.review_id.as_deref() != Some(review_id.as_str())
        || expected_installed_destination.is_some_and(|path| path != published.destination.as_path())
        || serde_json::to_value(&published.manifest).map_err(|error| error.to_string())?
            != serde_json::to_value(&app.manifest).map_err(|error| error.to_string())?
    {
        return Err(format!("Root directory publication does not match the confirmed App; check with `yu app install --recover {}`", app.manifest.id));
    }
    let installed = installation::verify_installed_app(&published.destination, &app.manifest.id)
        .map_err(|error| format!("{error}; check with `yu app install --recover {}`", app.manifest.id))?;
    if crate::provenance::runtime::PackageRef::of(&installed) != expected {
        return Err(format!("Installed App differs from Root's confirmed directory publication; check with `yu app install --recover {}`", app.manifest.id));
    }
    Ok(published)
}

pub(super) fn provenance_cmd(command: &str, args: &[String]) -> Result<Value, String> {
    if let Some(withdrawal) = crate::provenance::cli::withdrawal_command(command, args)? {
        use crate::provenance::cli::WithdrawalCommand;
        let (params, mut policy) = match withdrawal {
            WithdrawalCommand::Reconcile(target) => {
                // This own-policy write must happen even if Root cannot be reached.
                let policy = crate::provenance::cli::run(command, args)?;
                (json!({ "action": "reconcile", "target": target }), Some(policy))
            }
            WithdrawalCommand::Status(request_id) => (json!({
                "action": "status", "request_id": request_id,
            }), None),
            WithdrawalCommand::Recover(request_id) => (json!({
                "action": "recover", "request_id": request_id,
            }), None),
        };
        let root = request_withdrawal(params);
        return match policy.as_mut() {
            Some(policy) => {
                policy["root_retirement"] = match root {
                    Ok(result) => result,
                    Err(error) => json!({
                        "root_retirement_confirmed": false,
                        "scope": "apps_only", "state": "unconfirmed", "error": error,
                    }),
                };
                Ok(policy.clone())
            }
            None => root,
        };
    }
    if command != "rollback" {
        return crate::provenance::cli::run(command, args);
    }
    provenance_app_rollback(args)
}

fn request_withdrawal(params: Value) -> Result<Value, String> {
    let expected = params.clone();
    let response = crate::yuosd::client::request_blocking(
        crate::yuosd::config::socket_path(),
        crate::yuosd::protocol::Request::build(
            crate::yuosd::routes::Command::ProvenanceTrustWithdrawal, params,
        ),
    ).map_err(|error| format!(
        "Root retirement is unconfirmed: {error}. Own policy was not restored; reconcile or query the retained outcome."
    ))?;
    if !response.ok {
        let error = response.error.ok_or("Root reconciliation returned no error detail")?;
        return Err(crate::errors::error_with_details(
            &error.code, &error.message, error.data.unwrap_or(Value::Null),
        ).to_string());
    }
    let result = response.result.ok_or("Root reconciliation returned no outcome")?;
    validate_withdrawal_outcome(&expected, &result)?;
    Ok(result)
}

fn validate_withdrawal_outcome(expected: &Value, result: &Value) -> Result<(), String> {
    let invalid = || "Root retirement response is incomplete or inconsistent; retirement remains unconfirmed".to_string();
    let id = result.get("request_id").and_then(Value::as_str).ok_or_else(invalid)?;
    if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || result.get("scope").and_then(Value::as_str) != Some("apps_only")
        || expected.get("request_id").is_some_and(|expected| expected.as_str() != Some(id))
        || expected.get("target").is_some_and(|target| result.get("target") != Some(target))
    {
        return Err(invalid());
    }
    let confirmed = result.get("root_retirement_confirmed").and_then(Value::as_bool).ok_or_else(invalid)?;
    let state = result.get("state").and_then(Value::as_str).ok_or_else(invalid)?;
    if !matches!(state, "selecting" | "retiring" | "indeterminate" | "retired")
        || confirmed != (state == "retired")
    {
        return Err(invalid());
    }
    let apps = result.get("apps").and_then(Value::as_array).ok_or_else(invalid)?;
    if apps.len() > 1024 { return Err(invalid()); }
    let me = crate::provenance::fsec::effective_uid();
    for app in apps {
        let owner = app.get("owner_uid").and_then(Value::as_u64).ok_or_else(invalid)?;
        let name = app.get("app_id").and_then(Value::as_str).ok_or_else(invalid)?;
        let retired = app.get("retired").and_then(Value::as_bool).ok_or_else(invalid)?;
        let missing = app.get("supporting_evidence_missing").and_then(Value::as_bool).ok_or_else(invalid)?;
        if owner > u32::MAX as u64 || me != 0 && owner != me as u64
            || name.is_empty() || name.len() > 128 || name.chars().any(char::is_control)
            || confirmed && (!retired || missing)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod withdrawal_outcome_tests {
    use super::*;

    #[test]
    fn incomplete_or_pending_outcomes_never_confirm_retirement() {
        let expected = json!({"request_id": "a".repeat(32)});
        assert!(validate_withdrawal_outcome(&expected, &json!({
            "root_retirement_confirmed": true,
        })).is_err());
        let mut outcome = json!({
            "request_id": "a".repeat(32), "scope": "apps_only",
            "root_retirement_confirmed": true, "state": "indeterminate", "apps": [],
        });
        assert!(validate_withdrawal_outcome(&expected, &outcome).is_err());
        outcome["state"] = json!("retired");
        assert!(validate_withdrawal_outcome(&expected, &outcome).is_ok());
        outcome["request_id"] = json!("b".repeat(32));
        assert!(validate_withdrawal_outcome(&expected, &outcome).is_err());
    }
}

fn provenance_app_rollback(args: &[String]) -> Result<Value, String> {
    let Some((retained, destination)) = crate::provenance::cli::resolve_app_rollback(args)? else {
        return crate::provenance::cli::run("rollback", args);
    };
    require_directory_root()?;
    let destination = destination.canonicalize()
        .map_err(|error| format!("App rollback requires its existing installed destination: {error}"))?;
    let local_root = apps_dir();
    let source = retained.dir();
    let install = installation::DirectoryInstall::prepare(source, &local_root)?;
    let app = install.preview()?;
    let expected = crate::provenance::runtime::PackageRef::of(&retained);
    if crate::provenance::runtime::PackageRef::of(app.require_verified()?) != expected {
        return Err("Retained App artifact changed after rollback selection".into());
    }
    let published = publish_confirmed_directory(
        &app, source, &local_root, true, false, Some(&destination),
    )?;
    crate::provenance::audit("provenance.rollback", json!({
        "package_kind": expected.kind.as_str(),
        "package_id": expected.id,
        "content_digest": expected.content_digest,
    }));
    Ok(json!({
        "rolled_back": true,
        "kind": expected.kind.as_str(),
        "id": expected.id,
        "content_digest": expected.content_digest,
        "live_dir": published.destination,
        "system_review_id": published.review_id,
        "permissions_granted": false,
    }))
}

fn install_cmd_with_publisher(
    args: &[String],
    publisher: &mut InstallPublisher<'_>,
) -> Result<Option<String>, String> {
    let source_arg = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .cloned()
        .ok_or_else(|| {
            "usage: yu app install <source-dir> [--review] [--yes] [--force]".to_string()
        })?;
    let review_only = args.iter().any(|a| a == "--review");
    let auto_yes = args.iter().any(|a| a == "--yes");
    let force = args.iter().any(|a| a == "--force");
    let dev_trust = args.iter().any(|a| a == "--dev-trust");

    let source = PathBuf::from(&source_arg);
    let local_root = apps_dir();
    let install = installation::DirectoryInstall::prepare(&source, &local_root)?;

    if review_only {
        let app = install.preview()?;
        let review = apps::permission_review::PermissionReview::from_manifest(&app.manifest)?;
        return Ok(Some(
            json!({
                "app": app.manifest.id,
                "installed": false,
                "review_only": true,
                "provenance": app.provenance_facts(),
                "permission_review": review,
            })
            .to_string(),
        ));
    }

    if dev_trust {
        return Err("Developer directory installation is blocked until Root can publish a complete quarantined tree without vendor or existing developer trust; sign the App instead. No files or trust grants were changed".into());
    }
    let published = publisher(&install, &source, &local_root, force, auto_yes)?;
    let manifest = published.manifest;
    let permission_review = apps::permission_review::PermissionReview::from_manifest(&manifest)?;

    let mut envelope = json!({
        "app": manifest.id,
        "installed": true,
        "source": source.display().to_string(),
        "dest": published.destination.display().to_string(),
        "copied": !published.in_place,
        "in_place": published.in_place,
        "provenance": published.provenance,
        "permission_review": permission_review,
        "system_review_id": published.review_id,
    });

    // If the app declares a `desktop` surface, emit a freedesktop
    // launcher so it appears in the applibrary/launcher. The launcher's
    // Exec routes through `yu app <id> <exec>` so the GUI process is
    // kernel-spawned and inherits the app's identity and audit.
    match write_desktop_entry(&manifest) {
        Ok(Some(path)) => {
            envelope["desktop"] = json!({ "generated": true, "path": path });
        }
        Ok(None) => {}
        Err(e) => {
            // Non-fatal: the app is installed and usable headlessly even
            // if the launcher couldn't be written (e.g. unwritable
            // /usr/share/applications). Surface the reason for the operator.
            envelope["desktop"] = json!({ "generated": false, "error": e });
        }
    }

    Ok(Some(envelope.to_string()))
}

/// `yu app create <id> [--kind cli|desktop|both] [--dir <parent>]
/// [--force]` — scaffold a new app from a template.
///
/// Generates `<parent>/<id>/` (parent defaults to the current dir)
/// containing:
///   * `app.json` — a valid manifest for the chosen surface kind. For
///     `cli`/`both` it includes a sample `operations` entry; for
///     `desktop`/`both` it includes a `desktop` block so `yu app
///     install` will emit a launcher.
///   * `main.py` — a Python entry with the selected `@command` and/or
///     `@desktop` stubs.
///
/// Validate the manifest before writing. Even with `--force`, only an
/// empty directory or a complete, unedited scaffold for this id is eligible.
pub(super) fn create_cmd(args: &[String]) -> Result<Option<String>, String> {
    const USAGE: &str =
        "usage: yu app create <id> [--kind cli|desktop|both] [--dir <parent>] [--force]";
    let (mut id, mut kind, mut parent) = (None, None, None);
    let mut force = false;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--help" | "-h" => return Err(USAGE.into()),
            "--kind" | "--dir" => {
                let slot = if arg == "--kind" {
                    &mut kind
                } else {
                    &mut parent
                };
                if slot.is_some() {
                    return Err(format!("{arg} may only be provided once"));
                }
                let value = args
                    .next()
                    .filter(|s| !s.trim().is_empty() && !s.starts_with('-') && !s.contains('\0'))
                    .ok_or_else(|| format!("{arg} requires a value"))?;
                *slot = Some(value);
            }
            "--force" if !force => force = true,
            "--force" => return Err("--force may only be provided once".into()),
            flag if flag.starts_with('-') => {
                return Err(format!("unknown flag `{flag}` for `yu app create`"));
            }
            _ if id.is_some() => return Err("yu app create requires exactly one app id".into()),
            _ => id = Some(arg),
        }
    }
    let id = id.ok_or(USAGE)?;
    if !is_scaffold_id(id) {
        return Err(format!(
            "invalid app id `{id}`: must match [a-z][a-z0-9_-]*"
        ));
    }

    let kind = kind.unwrap_or("cli");
    let &(_, want_ops, want_desktop) = SCAFFOLD_KINDS
        .iter()
        .find(|(name, _, _)| *name == kind)
        .ok_or_else(|| format!("unknown --kind `{kind}`: expected cli, desktop, or both"))?;
    let dest = Path::new(parent.unwrap_or(".")).join(id);
    let manifest_body = scaffold_app_json(id, want_ops, want_desktop);
    let entry_body = scaffold_main_py(id, want_ops, want_desktop);
    let manifest = apps::AppManifest::from_json(&manifest_body)
        .map_err(|e| format!("internal: generated manifest is invalid: {e}"))?;
    manifest
        .validate()
        .map_err(|e| format!("internal: generated manifest failed validation: {e}"))?;
    let warning = scaffold::publish(&dest, id, kind, force, &manifest_body, &entry_body)
        .map_err(|e| {
            format!(
                "cannot create `{}`: {e}. Check the destination manually.",
                dest.display()
            )
        })?;

    let mut envelope = json!({
        "app": id,
        "created": true,
        "kind": kind,
        "dir": dest.display().to_string(),
        "files": [
            dest.join("app.json").display().to_string(),
            dest.join("main.py").display().to_string(),
        ],
        "next": format!("Edit the stubs, then run `yu app install {}`.", dest.display()),
    });
    if let Some(message) = warning {
        envelope["warning"] = json!(message);
    }
    Ok(Some(envelope.to_string()))
}

const SCAFFOLD_KINDS: [(&str, bool, bool); 3] = [
    ("cli", true, false),
    ("desktop", false, true),
    ("both", true, true),
];

mod scaffold {
    use std::fs;
    use std::io::{self, Write};
    use std::path::{Component, Path, PathBuf};

    pub(super) fn publish(
        dest: &Path,
        id: &str,
        kind: &str,
        force: bool,
        manifest: &str,
        entry: &str,
    ) -> io::Result<Option<String>> {
        let mut path = PathBuf::new();
        let mut parts = dest.components();
        while let Some(part) = parts.next() {
            path.push(part);
            let suffix = parts.as_path();
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_symlink() => {
                    if suffix.as_os_str().is_empty() {
                        return Err(io::Error::other("destination is a symbolic link"));
                    }
                    if force {
                        return Err(io::Error::other(format!(
                            "--force cannot follow the symbolic link `{}`",
                            path.display()
                        )));
                    }
                    // Resolve a normal creation's parent link once, including
                    // for any cleanup of newly created empty directories.
                    path = fs::canonicalize(&path).map_err(|e| {
                        io::Error::other(format!(
                            "cannot resolve symbolic link `{}`: {e}",
                            path.display()
                        ))
                    })?;
                    if !path.is_dir() {
                        return Err(io::Error::other(format!(
                            "symbolic link target `{}` is not a directory",
                            path.display()
                        )));
                    }
                }
                Ok(meta) if !meta.is_dir() => {
                    return Err(io::Error::other(format!(
                        "`{}` is not a directory",
                        path.display()
                    )));
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if suffix
                        .components()
                        .any(|c| !matches!(c, Component::Normal(_)))
                    {
                        return Err(io::Error::other("ambiguous --dir after a missing directory"));
                    }
                    // Create every missing name exclusively. A concurrent creator
                    // cannot turn this path into an overwrite, even with --force.
                    let mut pending = Pending::default();
                    pending.create(&path, suffix, manifest, entry)?;
                    pending.commit();
                    return Ok(None);
                }
                Err(e) => return Err(e),
            }
        }
        if !force {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination already exists. Use --force only for an unedited scaffold",
            ));
        }
        replace(dest, id, kind, manifest, entry)
    }

    // Only private staging files can be unlinked on error. Once a path is
    // public, an editor may already have changed it or replaced its parent.
    #[derive(Default)]
    struct Pending {
        private_files: Option<Vec<PathBuf>>,
        dirs: Vec<PathBuf>,
    }

    impl Pending {
        fn create(
            &mut self,
            root: &Path,
            suffix: &Path,
            manifest: &str,
            entry: &str,
        ) -> io::Result<()> {
            let mut app = root.to_owned();
            fs::create_dir(&app)?;
            self.dirs.push(app.clone());
            for component in suffix {
                app.push(component);
                fs::create_dir(&app)?;
                self.dirs.push(app.clone());
            }
            // Write the manifest last so discovery cannot see a missing entry.
            for (name, body) in [("main.py", entry), ("app.json", manifest)] {
                let path = app.join(name);
                let mut file = fs::File::create_new(&path)?;
                if let Some(files) = &mut self.private_files {
                    files.push(path);
                }
                file.write_all(body.as_bytes())?;
                file.sync_all()?;
            }
            Ok(())
        }

        fn commit(&mut self) {
            self.private_files = None;
            self.dirs.clear();
        }
    }

    impl Drop for Pending {
        fn drop(&mut self) {
            for file in self.private_files.iter().flatten() {
                let _ = fs::remove_file(file);
            }
            for dir in self.dirs.iter().rev() {
                let _ = fs::remove_dir(dir);
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn replace(_: &Path, _: &str, _: &str, _: &str, _: &str) -> io::Result<Option<String>> {
        Err(io::Error::other(
            "safe replacement of an existing scaffold requires Linux",
        ))
    }

    #[cfg(target_os = "linux")]
    use linux::replace;

    #[cfg(target_os = "linux")]
    mod linux {
        use super::super::{scaffold_app_json, scaffold_main_py, SCAFFOLD_KINDS};
        use super::{fs, io, Component, Path, PathBuf, Pending};
        use crate::provenance::fsec::DirHandle;
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};

        fn pinned(dir: &DirHandle) -> PathBuf {
            PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
        }

        // Both files must come from the same unedited template for this exact id.
        // Bound the inventory and reads even when the destination is unrelated.
        fn inspect(dir: &DirHandle, id: &str) -> io::Result<Option<&'static str>> {
            let entries = dir.entries_bounded(None, 2)?;
            if entries.is_empty() {
                return Ok(None);
            }
            if entries.iter().any(|(_, file)| file.is_symlink) {
                return Err(io::Error::other("--force cannot replace symbolic links"));
            }
            let reject = || {
                io::Error::other("--force requires an empty directory or an unedited scaffold")
            };
            let [(app, manifest), (py, entry)] = entries.as_slice() else {
                return Err(reject());
            };
            if app != "app.json"
                || py != "main.py"
                || entries
                    .iter()
                    .any(|(_, file)| !file.is_file || file.nlink != 1)
            {
                return Err(reject());
            }
            let json_file = dir.open_file(app)?;
            let entry_file = dir.open_file(py)?;
            if json_file.meta() != *manifest || entry_file.meta() != *entry {
                return Err(reject());
            }
            for (kind, ops, desktop) in SCAFFOLD_KINDS {
                let json = scaffold_app_json(id, ops, desktop);
                let python = scaffold_main_py(id, ops, desktop);
                if manifest.size == json.len() as u64
                    && entry.size == python.len() as u64
                    && json_file.read_bounded(manifest.size)? == json.as_bytes()
                    && entry_file.read_bounded(entry.size)? == python.as_bytes()
                {
                    return Ok(Some(kind));
                }
            }
            Err(reject())
        }

        fn recheck(path: &Path, dir: &DirHandle, id: &str, kind: Option<&str>) -> io::Result<()> {
            let expected = fs::metadata(pinned(dir))?;
            let current = fs::symlink_metadata(path)?;
            if (expected.dev(), expected.ino()) != (current.dev(), current.ino())
                || inspect(dir, id)? != kind
            {
                return Err(io::Error::other("destination changed during creation"));
            }
            Ok(())
        }

        fn exchange(from: &Path, to: &Path) -> io::Result<()> {
            let from = CString::new(from.as_os_str().as_bytes())?;
            let to = CString::new(to.as_os_str().as_bytes())?;
            // Both paths start at pinned descriptors and the C strings live
            // throughout the syscall. Never fall back to a clobbering rename.
            let result = unsafe {
                libc::syscall(
                    libc::SYS_renameat2,
                    libc::AT_FDCWD,
                    from.as_ptr(),
                    libc::AT_FDCWD,
                    to.as_ptr(),
                    libc::RENAME_EXCHANGE,
                )
            };
            if result == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            Err(io::Error::other(format!(
                "cannot safely replace the existing scaffold without atomic directory exchange: {error}"
            )))
        }

        pub(super) fn replace(
            dest: &Path,
            id: &str,
            kind: &str,
            manifest: &str,
            entry: &str,
        ) -> io::Result<Option<String>> {
            // Reopen every component without following links for an overwrite.
            let base = if dest.is_absolute() { "/" } else { "." };
            let mut parent = DirHandle::open(Path::new(base))?;
            if !pinned(&parent).is_dir() {
                return Err(io::Error::other("safe replacement requires /proc/self/fd"));
            }
            for part in dest.parent().expect("validated app id").components() {
                if !matches!(part, Component::RootDir | Component::CurDir) {
                    parent = DirHandle::open(&pinned(&parent).join(part))?;
                }
            }
            let target = pinned(&parent).join(id);
            let original = DirHandle::open(&target)?;
            let old_kind = inspect(&original, id)?;
            if old_kind == Some(kind) {
                return Ok(None);
            }

            let name = format!(".yu-create-{}", uuid::Uuid::new_v4());
            let staging = pinned(&parent).join(&name);
            fs::DirBuilder::new().mode(0o700).create(&staging)?;
            let stage = DirHandle::open(&staging).inspect_err(|_| {
                let _ = fs::remove_dir(&staging);
            })?;
            let mut pending = Pending {
                private_files: Some(Vec::new()),
                dirs: vec![staging.clone()],
            };
            let tree = pinned(&stage).join("tree");
            pending.create(&tree, Path::new(""), manifest, entry)?;
            let next = DirHandle::open(&tree)?;
            recheck(&target, &original, id, old_kind)?;
            exchange(&tree, &target)?;
            pending.commit();

            // Either directory may now have open writers. Never unlink files
            // which were visible at the destination, even after a rollback.
            let backup_dir = dest.with_file_name(name);
            let backup = backup_dir.join("tree");
            if let Err(changed) = recheck(&tree, &original, id, old_kind) {
                let rollback = recheck(&target, &next, id, Some(kind))
                    .and_then(|()| exchange(&tree, &target));
                let outcome = match rollback {
                    Ok(()) => "exchange rolled back".to_owned(),
                    Err(e) => format!("could not roll back: {e}"),
                };
                return Err(io::Error::other(format!(
                    "{changed}, {outcome}. Inspect `{}` manually",
                    backup.display()
                )));
            }
            if old_kind.is_some() || fs::remove_dir(&tree).is_err() {
                return Ok(Some(format!(
                    "Previous directory preserved at `{}`",
                    backup.display()
                )));
            }
            Ok(fs::remove_dir(&staging)
                .err()
                .map(|e| format!("Check `{}` manually: {e}", backup_dir.display())))
        }
    }
}

/// Same id rule the manifest validator enforces (`[a-z][a-z0-9_-]*`),
/// applied up front so we don't scaffold a tree the kernel rejects.
fn is_scaffold_id(s: &str) -> bool {
    let mut bytes = s.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_lowercase() => {}
        _ => return false,
    }
    bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Build a valid `app.json` for the requested surfaces. Kept as a
/// literal template (rather than serializing structs) so the output is
/// human-friendly and easy for the developer to extend.
fn scaffold_app_json(id: &str, want_ops: bool, want_desktop: bool) -> String {
    let mut blocks: Vec<String> = Vec::new();
    blocks.push(format!("  \"id\": \"{id}\""));
    blocks.push("  \"version\": \"0.1.0\"".to_string());
    blocks.push(format!("  \"name\": {{ \"en\": \"{id}\" }}"));
    blocks.push(format!(
        "  \"summary\": {{ \"en\": \"{id} — a Yu OS app.\" }}"
    ));
    blocks.push("  \"runtime\": \"python\"".to_string());
    blocks.push("  \"entry\": \"main.py\"".to_string());

    if want_ops {
        blocks.push(
            r#"  "operations": {
    "greet": {
      "label": { "en": "Print a friendly greeting" },
      "args": [
        { "name": "name", "kind": "text", "required": false }
      ]
    }
  }"#
            .to_string(),
        );
    }

    if want_desktop {
        blocks.push(
            r#"  "desktop": {
    "exec": "--gui",
    "categories": ["Utility"],
    "single_instance": true
  }"#
            .to_string(),
        );
    }

    format!("{{\n{}\n}}\n", blocks.join(",\n"))
}

/// Build a `main.py` that marks the command-line function with
/// `@command` and the desktop window with `@desktop`.
fn scaffold_main_py(id: &str, want_ops: bool, want_desktop: bool) -> String {
    let imports = match (want_ops, want_desktop) {
        (true, true) => "command, desktop",
        (true, false) => "command",
        _ => "desktop",
    };
    let mut out = format!("\"\"\"{id} — a Yu OS app.\"\"\"\n\nfrom yuos_sdk.app import {imports}\n");

    if want_ops {
        out.push_str("\n\n@command\n");
        out.push_str("def greet(args):\n");
        out.push_str(&format!("    \"\"\"Runs for `yu app {id} greet [name]`.\"\"\"\n"));
        out.push_str("    name = args[0] if args else \"world\"\n");
        out.push_str("    return {\"message\": f\"Hello, {name}!\"}\n");
    }

    if want_desktop {
        out.push_str("\n\n@desktop\n");
        out.push_str("def main():\n");
        out.push_str(&format!(
            "    \"\"\"Runs from the App launcher or `yu app {id} --gui`.\"\"\"\n"
        ));
        out.push_str("    # Open your window here with any GUI toolkit.\n");
        out.push_str("    print(\"Window opened\")\n");
    }
    out
}

///
/// Writes `<applications_dir>/com.yuos.<Id>.desktop` with
/// `Exec=yu app <id> <exec> [%F]`. Routing the launch through
/// `yu app <id> ...` (rather than exec-ing the app binary) is what
/// makes the GUI process kernel-spawned, so `YUOS_APP_ID` identity,
/// audit, and consent apply exactly as on the headless path.
///
/// Returns `Ok(None)` if the app has no `desktop` block. Best-effort
/// runs `update-desktop-database` afterwards; failure there is ignored
/// (the entry is still valid).
fn write_desktop_entry(manifest: &apps::AppManifest) -> Result<Option<String>, String> {
    let Some(desktop) = manifest.desktop.as_ref() else {
        return Ok(None);
    };

    let id = &manifest.id;
    let name = desktop
        .name
        .as_ref()
        .filter(|name| name.has_english())
        .unwrap_or(&manifest.name);
    let icon = desktop
        .icon
        .as_deref()
        .or(manifest.icon.as_deref())
        .unwrap_or(id);

    // Field code: only request file arguments when the app declares
    // MIME associations, otherwise launch with no arguments.
    let exec_line = if desktop.mime_types.is_empty() {
        format!("yu app {id} {} ", desktop.exec)
    } else {
        format!("yu app {id} {} %F", desktop.exec)
    };
    let exec_line = exec_line.trim_end().to_string();

    // Categories: always tag X-YuOS, then the app's own (validated to
    // contain no ';' or control chars at manifest parse time).
    let mut cats = vec!["X-YuOS".to_string()];
    cats.extend(desktop.categories.iter().cloned());

    let mut entry = String::new();
    entry.push_str("[Desktop Entry]\n");
    entry.push_str("Type=Application\n");
    entry.push_str("Version=1.0\n");
    entry.push_str(&desktop_text("Name", name));
    entry.push_str(&desktop_text("Comment", &manifest.summary));
    entry.push_str(&format!("Exec={exec_line}\n"));
    entry.push_str(&format!("Icon={icon}\n"));
    entry.push_str("Terminal=false\n");
    entry.push_str(&format!("Categories={};\n", cats.join(";")));
    if !desktop.mime_types.is_empty() {
        entry.push_str(&format!("MimeType={};\n", desktop.mime_types.join(";")));
    }
    if desktop.single_instance {
        entry.push_str("SingleMainWindow=true\n");
    }
    // Provenance marker so the launcher / audit tooling can tell a
    // Yu OS app entry from an ordinary system .desktop.
    entry.push_str(&format!("X-YUOS-App-Id={id}\n"));

    let dir = applications_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let file = dir.join(format!("com.yuos.{id}.desktop"));
    std::fs::write(&file, entry).map_err(|e| format!("write {}: {e}", file.display()))?;

    // Refresh the MIME/desktop cache so associations take effect without
    // a relogin. Best-effort: a missing tool or read-only cache is fine.
    let _ = std::process::Command::new("update-desktop-database")
        .arg(&dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    Ok(Some(file.display().to_string()))
}

/// `Name=…`, and `Name[zh_CN]=…` for each translation.
fn desktop_text(key: &str, text: &crate::i18n::LocalizedText) -> String {
    text.iter()
        .map(|(language, value)| match language {
            "en" => format!("{key}={value}\n"),
            _ => format!("{key}[{}]={value}\n", language.replace('-', "_")),
        })
        .collect()
}

/// `yu app pack <dir> [--out <file.deb>] [--arch all|amd64|arm64]` —
/// validate and package an App directory into a clean `.deb` for Store submission.
pub(super) fn pack_cmd(args: &[String]) -> Result<Option<String>, String> {
    let mut source: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut arch = "all".to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "usage: yu app pack <dir> [--out <file.deb>] [--arch all|amd64|arm64]".to_string())?;
                out = Some(PathBuf::from(val));
                i += 2;
            }
            "--arch" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "usage: yu app pack <dir> [--out <file.deb>] [--arch all|amd64|arm64]".to_string())?;
                arch = val.clone();
                i += 2;
            }
            flag if flag.starts_with('-') => {
                return Err(format!("unknown flag `{flag}` for `yu app pack`"));
            }
            positional => {
                if source.is_some() {
                    return Err("usage: yu app pack <dir> [--out <file.deb>] [--arch all|amd64|arm64]".to_string());
                }
                source = Some(PathBuf::from(positional));
                i += 1;
            }
        }
    }
    let source = source.ok_or_else(|| {
        "usage: yu app pack <dir> [--out <file.deb>] [--arch all|amd64|arm64]".to_string()
    })?;
    let result = apps::pack::pack_app_deb(&source, out.as_deref(), &arch)?;
    Ok(Some(result.to_string()))
}

/// `yu app submit <file.deb> [--repo <owner/repo>] [--dir <path>]` —
/// submit a packaged `.deb` archive to the Store review queue.
pub(super) fn submit_cmd(args: &[String]) -> Result<Option<String>, String> {
    let mut deb: Option<PathBuf> = None;
    let mut repo = apps::pack::DEFAULT_STORE_REPO.to_string();
    let mut dir: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--repo" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "usage: yu app submit <file.deb> [--repo <owner/repo>] [--dir <path>]".to_string())?;
                repo = val.clone();
                i += 2;
            }
            "--dir" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "usage: yu app submit <file.deb> [--repo <owner/repo>] [--dir <path>]".to_string())?;
                dir = Some(PathBuf::from(val));
                i += 2;
            }
            flag if flag.starts_with('-') => {
                return Err(format!("unknown flag `{flag}` for `yu app submit`"));
            }
            positional => {
                if deb.is_some() {
                    return Err("usage: yu app submit <file.deb> [--repo <owner/repo>] [--dir <path>]".to_string());
                }
                deb = Some(PathBuf::from(positional));
                i += 1;
            }
        }
    }
    let deb = deb.ok_or_else(|| {
        "usage: yu app submit <file.deb> [--repo <owner/repo>] [--dir <path>]".to_string()
    })?;
    let result = apps::pack::submit_app_deb(&deb, &repo, dir.as_deref())?;
    Ok(Some(result.to_string()))
}

/// `yu app dev <dir> <command> [args...]` (or `yu app ./<dir> <command> [args...]`) —
/// run a local App directory during development.
pub(super) fn dev_cmd(args: &[String], stdin_data: Option<Vec<u8>>) -> Result<Option<String>, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let (Some(dir_arg), Some(command)) = (args.first(), args.get(1)) else {
        return Err("usage: yu app dev <dir> <command> [args...]".to_string());
    };
    let cmd_args = &args[2..];
    let dir = Path::new(dir_arg);
    if !dir.is_dir() {
        return Err(format!("App directory `{}` does not exist", dir.display()));
    }
    let manifest_path = dir.join("app.json");
    if !manifest_path.is_file() {
        return Err(format!("App directory `{}` has no app.json", dir.display()));
    }
    let body = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
    let manifest = apps::AppManifest::from_json(&body)
        .map_err(|e| format!("parse {}: {e}", manifest_path.display()))?;
    let app_probe = apps::App {
        manifest: manifest.clone(),
        dir: dir.to_path_buf(),
        provenance: Err("unverified local development source".into()),
    };
    let violations = apps::lint::app_lint_violations(&app_probe);
    if !violations.is_empty() {
        return Err(format!(
            "App failed lint checks: {}",
            serde_json::to_string(&violations).unwrap_or_default()
        ));
    }

    let (is_gui, entry_rel, bound_args) = if let Some(gui) = manifest.gui_entry_for_cli(command)? {
        (true, gui.entry.to_string(), cmd_args.to_vec())
    } else if let Some(op) = manifest.operations.get(command.as_str()) {
        let bound = crate::bridge::bind_dev_operation_argv(op, cmd_args)?;
        let entry = manifest
            .entry
            .clone()
            .unwrap_or_else(|| manifest.runtime.default_entry().to_string());
        (false, entry, bound)
    } else {
        let valid: Vec<&String> = manifest.operations.keys().collect();
        return Err(format!(
            "unknown command `{command}` for `{}`. available: {valid:?}",
            manifest.id
        ));
    };

    let entry_path = dir
        .canonicalize()
        .unwrap_or_else(|_| dir.to_path_buf())
        .join(&entry_rel);
    if !entry_path.is_file() {
        return Err(format!(
            "declared entrypoint `{entry_rel}` does not exist in {}",
            dir.display()
        ));
    }

    let app_data = Path::new(&super::data_dir()).join("apps").join(&manifest.id);
    std::fs::create_dir_all(&app_data)
        .map_err(|e| format!("create {}: {e}", app_data.display()))?;
    let data_dir_str = app_data.to_string_lossy().to_string();
    let apps_dir_str = apps_dir().to_string_lossy().to_string();
    let args_json = serde_json::to_string(&bound_args)
        .map_err(|e| format!("serialize args: {e}"))?;

    let mut proc = match manifest.runtime {
        crate::caps::manifest::Runtime::Python => {
            let python = if cfg!(windows) { "python" } else { "python3" };
            let wrapper = crate::bridge::python_wrapper(
                &entry_path,
                command,
                &bound_args,
                &data_dir_str,
                &apps_dir_str,
            )?;
            let mut cmd = Command::new(python);
            cmd.arg("-c").arg(wrapper);
            cmd
        }
        crate::caps::manifest::Runtime::Node => {
            let mut cmd = Command::new("node");
            cmd.arg(&entry_path);
            cmd
        }
        crate::caps::manifest::Runtime::Shell => {
            let mut cmd = Command::new("sh");
            cmd.arg(&entry_path);
            cmd
        }
        crate::caps::manifest::Runtime::Binary => Command::new(&entry_path),
    };

    proc.current_dir(dir)
        .env("YUOS_DEV_MODE", "1")
        .env("YUOS_APP_ID", &manifest.id)
        .env("YUOS_COMMAND", command)
        .env("YUOS_ARGS_JSON", &args_json)
        .env("YUOS_DATA_DIR", &data_dir_str)
        .env("YUOS_APPS_DIR", &apps_dir_str);
    if manifest.permissions.contains(&crate::caps::AppPermission::Ai)
        && env::var_os("YUOS_DEV_AI_URL").is_none()
    {
        proc.env("YUOS_DEV_AI_URL", "http://127.0.0.1:11434/v1");
    }
    if env::var_os("YUOS_SDK_PYTHON_DIR").is_none() {
        let repo_sdk = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .map(|root| root.join("yuos-sdk").join("python").join("src"));
        if let Some(sdk) = repo_sdk.filter(|p| p.is_dir()) {
            proc.env("YUOS_SDK_PYTHON_DIR", sdk);
        }
    }
    if is_gui {
        proc.env("YUOS_APP_GUI", "1").arg(command).args(&bound_args);
    }

    if stdin_data.is_some() {
        proc.stdin(Stdio::piped());
    }
    proc.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = proc
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", entry_path.display()))?;
    if let (Some(data), Some(mut stdin)) = (stdin_data, child.stdin.take()) {
        stdin
            .write_all(&data)
            .map_err(|e| format!("write stdin: {e}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("wait for App: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("App exited with status {}", output.status)
        } else {
            stderr
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(if stdout.is_empty() { None } else { Some(stdout) })
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/router/app_commands.rs"
    ));
}
