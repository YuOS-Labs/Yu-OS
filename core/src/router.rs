mod app_commands;
mod object_commands;
mod operation_commands;
pub(crate) mod system_review;

use std::env;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Value, json};

use crate::agent;
use crate::ai;
use crate::apps;
use crate::audit;
use crate::bridge;
use crate::caps;
use crate::checkpoint;
use crate::cli_help::{self, builtin_apps, show_help_for, show_overview};
use crate::credential;
use crate::cron;
use crate::engine_pkg;
use crate::model;
use crate::perms;
use crate::service;
use crate::sysinfo;
use crate::triggers;
use crate::yuosd::routes::Command;
use app_commands::dispatch_app;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BROWSER_BRIDGE_REQUEST_BYTES: usize = 128 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandErrorKind {
    InvalidInput,
    NotAuthorized,
    Unavailable,
    Execution,
}

pub struct CommandError {
    kind: CommandErrorKind,
    command: String,
    message: String,
    source: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl CommandError {
    pub fn kind(&self) -> CommandErrorKind {
        self.kind
    }

    pub fn command(&self) -> &str {
        &self.command
    }

    fn execution(command: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: CommandErrorKind::Execution,
            command: command.into(),
            message: message.into(),
            source: None,
        }
    }

    fn credential(
        command: impl Into<String>,
        message: String,
        source: credential::CredentialError,
    ) -> Self {
        let kind = match source.kind() {
            credential::CredentialErrorKind::InvalidInput => CommandErrorKind::InvalidInput,
            credential::CredentialErrorKind::NotAuthorized => CommandErrorKind::NotAuthorized,
            credential::CredentialErrorKind::Unavailable
            | credential::CredentialErrorKind::Corrupt => CommandErrorKind::Unavailable,
            credential::CredentialErrorKind::NotFound
            | credential::CredentialErrorKind::External => CommandErrorKind::Execution,
        };
        Self {
            kind,
            command: command.into(),
            message,
            source: Some(Box::new(source)),
        }
    }
}

impl std::fmt::Debug for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandError")
            .field("kind", &self.kind)
            .field("command", &self.command)
            .field("message", &self.message)
            .field("has_source", &self.source.is_some())
            .finish()
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CommandError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}

pub type CommandResult<T> = Result<T, CommandError>;

fn apps_dir() -> PathBuf {
    PathBuf::from(env::var("YUOS_APPS_DIR").unwrap_or_else(|_| "/usr/lib/yuos/apps".into()))
}

/// Whether this standalone CLI invocation owns opaque process stdin/stdout.
pub fn app_stdio_uses_process_streams(args: &[String]) -> bool {
    app_commands::stdio_uses_process_streams(args)
}

/// Process-owned transport frontend, deliberately separate from model/internal
/// dispatch so an in-process caller cannot lend its own protocol streams.
pub fn dispatch_app_stdio(args: &[String]) -> Result<(), String> {
    if !app_stdio_uses_process_streams(args) {
        return Err("expected yu app stdio <id> <operation> [args...]".to_string());
    }
    app_commands::run_stdio(&args[2..])
}

/// Return whether argv explicitly selects stdin for an installed operation or
/// an exact MCP command's JSON arguments. Management, help, schema, and desktop
/// routes never read stdin eagerly.
pub fn app_operation_accepts_stdin(args: &[String]) -> bool {
    app_operation_accepts_stdin_in(args, &apps_dir())
}

fn app_operation_accepts_stdin_in(args: &[String], root: &Path) -> bool {
    if args.first().map(String::as_str) != Some("app") || args.len() < 3 {
        return false;
    }
    let app_id = &args[1];
    if matches!(
        app_id.as_str(),
        "lint" | "tool" | "install" | "create" | "stdio"
    ) {
        return false;
    }
    if app_commands::schema_requested(&args[3..]) {
        return false;
    }
    // Whether to read stdin eagerly is a parsing decision made before
    // any capability check; it grants nothing. The launch itself is
    // gated by `require_runnable`.
    apps::find(root, app_id)
        .and_then(|app| {
            if app_commands::command_uses_service(&app, &args[2]) {
                return Some(
                    args[3..] == ["--args-stdin"]
                        && apps::mcp_tool_for_command(&app.manifest, &args[2]).is_ok(),
                );
            }
            app.manifest
                .operations
                .get(&args[2])
                .map(|operation| operation.stdin)
        })
        .unwrap_or(false)
}

fn data_dir() -> String {
    crate::paths::data_dir().to_string_lossy().into_owned()
}

fn run_cron(command: &str, args: &[String]) -> Result<Value, String> {
    run_scheduler_command("cron", command, args, cron::run)
}

fn run_triggers(command: &str, args: &[String]) -> Result<Value, String> {
    run_scheduler_command("triggers", command, args, triggers::run)
}

fn run_scheduler_command(
    subsystem: &str,
    command: &str,
    args: &[String],
    local: fn(&str, &[String]) -> Result<Value, String>,
) -> Result<Value, String> {
    if !should_proxy_scheduler_command() {
        return local(command, args);
    }
    let params = json!({
        "subsystem": subsystem,
        "command": command,
        "args": args,
    });
    request_with_scheduler_consent(Command::SchedulerRun, params)
}

pub(crate) fn request_with_scheduler_consent(
    command: Command,
    params: Value,
) -> Result<Value, String> {
    match scheduler_route_request(command, &params) {
        Ok(result) => Ok(result),
        Err(error) => {
            let ids = scheduler_approval_requests(&error);
            if ids.is_empty() {
                return Err(error.message);
            }
            // Waiting in this process is what keeps the retry
            // authentic: yuosd re-derives the same uid/pid/start-time
            // identity on the follow-up call, so no decision, token or
            // session string has to travel between processes.
            wait_for_scheduler_approvals(&ids)?;
            scheduler_route_request(command, &params).map_err(|error| error.message)
        }
    }
}

/// A failed `scheduler.run` plus whatever structured payload the daemon
/// attached for this caller only.
struct SchedulerCallError {
    message: String,
    data: Option<Value>,
}

fn scheduler_route_request(command: Command, params: &Value) -> Result<Value, SchedulerCallError> {
    let request = crate::yuosd::protocol::Request::build(command, params.clone());
    let response =
        crate::yuosd::client::request_blocking(crate::paths::yuosd_socket_path(), request)
            .map_err(|error| SchedulerCallError {
                message: error.to_string(),
                data: None,
            })?;
    if response.ok {
        response.result.ok_or_else(|| SchedulerCallError {
            message: "yuosd scheduler response had no result".to_string(),
            data: None,
        })
    } else {
        let (message, data) = match response.error {
            Some(error) => (error.message, error.data),
            None => ("yuosd scheduler request failed".to_string(), None),
        };
        Err(SchedulerCallError { message, data })
    }
}

/// Approval request ids a denied scheduler command is waiting on, if
/// the daemon reported any. Ids are not authority — they only say which
/// decisions this caller needs.
fn scheduler_approval_requests(error: &SchedulerCallError) -> Vec<String> {
    error
        .data
        .as_ref()
        .filter(|data| data.get("status").and_then(Value::as_str) == Some("approval_required"))
        .and_then(|data| data.get("approval_requests"))
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Longest a scheduler command holds its place while the user decides.
pub(crate) const SCHEDULER_APPROVAL_WAIT: std::time::Duration = std::time::Duration::from_secs(120);
const SCHEDULER_APPROVAL_POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// Block until every listed request is decided. The wait is bounded,
/// ends immediately on a rejection, and reports a terminal error for
/// anything that is not a clean approval.
fn wait_for_scheduler_approvals(ids: &[String]) -> Result<(), String> {
    let deadline = Instant::now() + SCHEDULER_APPROVAL_WAIT;
    system_review::decide_or_announce(ids)?;
    loop {
        let result = request_yuosd(Command::PermissionStatus, json!({ "ids": ids }))?;
        let statuses = result
            .get("statuses")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut pending = false;
        for entry in &statuses {
            let id = entry.get("id").and_then(Value::as_str).unwrap_or("");
            match entry.get("status").and_then(Value::as_str) {
                Some("approved") => {}
                Some("pending" | "resolving") => pending = true,
                Some("denied") => return Err(format!("scheduler approval {id} was denied")),
                other => {
                    return Err(format!(
                        "scheduler approval {id} is no longer available ({})",
                        other.unwrap_or("unknown")
                    ));
                }
            }
        }
        if !pending {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "timed out after {}s waiting for scheduler approval",
                SCHEDULER_APPROVAL_WAIT.as_secs()
            ));
        }
        std::thread::sleep(SCHEDULER_APPROVAL_POLL);
    }
}

fn request_yuosd(command: Command, params: Value) -> Result<Value, String> {
    let response = send_yuosd(command, params)?;
    if response.ok {
        response
            .result
            .ok_or_else(|| format!("yuosd {command} response had no result"))
    } else {
        Err(response
            .error
            .map(|error| error.message)
            .unwrap_or_else(|| format!("yuosd {command} request failed")))
    }
}

fn request_browser_yuosd(params: Value) -> Result<Value, String> {
    request_wire_yuosd(Command::SystemBrowserControl, params)
}

fn send_yuosd(
    command: Command,
    params: Value,
) -> Result<crate::yuosd::protocol::Response, crate::yuosd::client::ClientError> {
    crate::yuosd::client::request_for_session(crate::yuosd::protocol::Request::build(
        command, params,
    ))
}

fn request_wire_yuosd(command: Command, params: Value) -> Result<Value, String> {
    wire_yuosd_response(command, send_yuosd(command, params))
}

fn request_gui_resource(command: Command, params: Value) -> Result<Value, String> {
    let request = crate::yuosd::protocol::Request::build(command, params);
    wire_yuosd_response(
        command,
        crate::yuosd::client::request_gui_resource_blocking(request),
    )
}

fn wire_yuosd_response(
    command: Command,
    response: Result<crate::yuosd::protocol::Response, crate::yuosd::client::ClientError>,
) -> Result<Value, String> {
    let response = response.map_err(|error| {
        let code = if error.may_have_dispatched() {
            "indeterminate"
        } else {
            "unavailable"
        };
        system_wire_failure(code, &error.to_string())
    })?;
    if response.ok {
        return response.result.ok_or_else(|| {
            system_wire_failure(
                "indeterminate",
                &format!("yuosd {command} response had no result"),
            )
        });
    }
    let error = response.error.ok_or_else(|| {
        system_wire_failure(
            "indeterminate",
            &format!("yuosd {command} request failed without an error"),
        )
    })?;
    Err(system_wire_failure(&error.code, &error.message))
}

fn browser_wire_failure(code: &str, message: &str) -> String {
    system_wire_failure(code, message)
}

fn system_wire_failure(code: &str, message: &str) -> String {
    let code = match code {
        "not_authorized" => "PERMISSION_DENIED",
        "unavailable" => "KERNEL_UNAVAILABLE",
        "indeterminate" => "INDETERMINATE",
        _ => "EXECUTION_FAILED",
    };
    json!({
        "error": message,
        "code": code,
    })
    .to_string()
}

fn session_or_host() -> String {
    env::var("YUOS_SESSION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("host-{}", std::process::id()))
}

fn should_proxy_scheduler_command() -> bool {
    #[cfg(unix)]
    {
        crate::paths::current_owner_uid_override().is_none() && unsafe { libc::geteuid() } != 0
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn audit_path() -> PathBuf {
    Path::new(&data_dir()).join("logs").join("audit.jsonl")
}

/// Main dispatch: parse CLI args and route to the appropriate handler.
pub fn dispatch(args: &[String]) -> Result<Option<String>, String> {
    dispatch_typed(args).map_err(|error| error.to_string())
}

pub fn dispatch_typed(args: &[String]) -> CommandResult<Option<String>> {
    dispatch_with_stdin_typed(args, None)
}

/// Dispatch a top-level CLI invocation with explicitly supplied stdin bytes.
///
/// Internal callers use [`dispatch`] and therefore cannot accidentally pass a
/// control pipe or service stdin through to an App.
pub fn dispatch_with_stdin(
    args: &[String],
    stdin_data: Option<Vec<u8>>,
) -> Result<Option<String>, String> {
    dispatch_with_stdin_typed(args, stdin_data).map_err(|error| error.to_string())
}

pub fn dispatch_with_stdin_typed(
    args: &[String],
    stdin_data: Option<Vec<u8>>,
) -> CommandResult<Option<String>> {
    if args.first().map(String::as_str) == Some("credential") {
        return dispatch_credential_typed(args);
    }
    let command = args.first().cloned().unwrap_or_else(|| "help".to_string());
    dispatch_with_stdin_impl(args, stdin_data)
        .map_err(|message| CommandError::execution(command, message))
}

/// The audit name of a credential command. Anything outside the known set is
/// caller-supplied text and is recorded under one fixed name.
fn credential_audit_command(command: &str) -> &'static str {
    match command {
        "store" => "store",
        "load" => "load",
        "revoke" => "revoke",
        "list" => "list",
        "match" => "match",
        "set-access" => "set-access",
        "bundle" => "bundle",
        "load-bundle" => "load-bundle",
        "oauth-login" => "oauth-login",
        "oauth-refresh" => "oauth-refresh",
        _ => "unknown",
    }
}

/// The audit class of a credential failure. The message itself can quote
/// arguments, so only the class is recorded.
fn credential_audit_error(kind: credential::CredentialErrorKind) -> &'static str {
    match kind {
        credential::CredentialErrorKind::InvalidInput => "invalid_input",
        credential::CredentialErrorKind::NotAuthorized => "not_authorized",
        credential::CredentialErrorKind::Unavailable => "unavailable",
        credential::CredentialErrorKind::Corrupt => "corrupt",
        credential::CredentialErrorKind::NotFound => "not_found",
        credential::CredentialErrorKind::External => "external",
    }
}

fn dispatch_credential_typed(args: &[String]) -> CommandResult<Option<String>> {
    let app_name = "credential";
    let help_only = args.len() == 1
        || (args.len() == 2 && matches!(args[1].as_str(), "--help" | "-h" | "help"));
    if help_only {
        let output = crate::cli_catalog::namespace_help(app_name).ok_or_else(|| {
            CommandError::execution(
                app_name,
                format!("no public help catalogue for: yu {app_name}"),
            )
        })?;
        return Ok(Some(output.to_string()));
    }
    if args.len() == 2 && args[1] == "--schema" {
        return cli_help::show_builtin_schema(app_name)
            .map_err(|message| CommandError::execution(app_name, message));
    }

    let command = &args[1];
    let cmd_args = args[2..].to_vec();
    if cmd_args.contains(&"--schema".to_string()) {
        return cli_help::show_command_schema(app_name, command)
            .map_err(|message| CommandError::execution(command, message));
    }

    let start = std::time::Instant::now();
    let audit_p = audit_path();
    let audit_command = credential_audit_command(command);
    match credential::run_typed(command, &cmd_args) {
        Ok(value) => {
            audit::log_entry(&audit_p, app_name, audit_command, &[], start, "ok", None);
            if value.is_null() {
                Ok(None)
            } else {
                Ok(Some(value.to_string()))
            }
        }
        Err(error) => {
            let raw = error.to_string();
            audit::log_entry(
                &audit_p,
                app_name,
                audit_command,
                &[],
                start,
                "error",
                Some(credential_audit_error(error.kind())),
            );
            let message = if let Some(recovery) = recovery_hint(&raw) {
                let mut output = json!({
                    "error": raw,
                    "recovery": recovery,
                });
                if let Some(code) = error_code_from_hint(&raw) {
                    output["code"] = json!(code);
                }
                output.to_string()
            } else {
                raw
            };
            Err(CommandError::credential(command, message, error))
        }
    }
}

fn parse_browser_bridge_request(
    provided: Option<&[u8]>,
) -> Result<serde_json::Map<String, Value>, String> {
    parse_internal_bridge_request(provided, BROWSER_BRIDGE_REQUEST_BYTES, "browser")
}

fn parse_internal_bridge_request(
    provided: Option<&[u8]>,
    max_bytes: usize,
    service: &str,
) -> Result<serde_json::Map<String, Value>, String> {
    let object = parse_internal_request_object(provided, max_bytes, service)?;
    if !object.contains_key("action") {
        return Err(format!("internal {service} request requires action"));
    }
    Ok(object)
}

fn parse_internal_request_object(
    provided: Option<&[u8]>,
    max_bytes: usize,
    service: &str,
) -> Result<serde_json::Map<String, Value>, String> {
    let owned;
    let bytes = if let Some(provided) = provided {
        provided
    } else {
        let mut data = Vec::new();
        std::io::stdin()
            .lock()
            .take(max_bytes.saturating_add(1) as u64)
            .read_to_end(&mut data)
            .map_err(|error| format!("read internal {service} request: {error}"))?;
        owned = data;
        &owned
    };
    if bytes.is_empty() {
        return Err(format!("internal {service} request is empty"));
    }
    if bytes.len() > max_bytes {
        return Err(format!(
            "internal {service} request exceeds {max_bytes} bytes"
        ));
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("decode internal {service} request: {error}"))?;
    let object = value
        .as_object()
        .cloned()
        .ok_or_else(|| format!("internal {service} request must be a JSON object"))?;
    if object.contains_key("session") {
        return Err(format!(
            "internal {service} request must not supply session authority"
        ));
    }
    Ok(object)
}

#[derive(Debug, Eq, PartialEq)]
struct DesktopBridgeArgs {
    action: String,
    identifier: Option<String>,
    app_id: Option<String>,
    workspace: Option<String>,
    uris: Vec<String>,
}

fn parse_desktop_bridge_args(args: &[String]) -> Result<DesktopBridgeArgs, String> {
    let action = args
        .get(1)
        .ok_or_else(|| "internal desktop command required".to_string())?
        .clone();
    let mut identifier = None;
    let mut app_id = None;
    let mut workspace = None;
    let mut uris = Vec::new();
    let mut index = 2;
    while index < args.len() {
        let flag = args[index].as_str();
        if !matches!(flag, "--identifier" | "--app-id" | "--uri" | "--workspace") {
            return Err(format!("unknown internal desktop flag: {flag}"));
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("{flag} requires a value"))?
            .clone();
        match flag {
            "--identifier" if identifier.is_none() => identifier = Some(value),
            "--app-id" if app_id.is_none() => app_id = Some(value),
            "--workspace" if workspace.is_none() => workspace = Some(value),
            "--uri" => uris.push(value),
            "--identifier" | "--app-id" | "--workspace" => {
                return Err(format!("{flag} may only be provided once"));
            }
            _ => unreachable!("validated internal desktop flag"),
        }
        index += 2;
    }
    Ok(DesktopBridgeArgs {
        action,
        identifier,
        app_id,
        workspace,
        uris,
    })
}

fn dispatch_with_stdin_impl(
    args: &[String],
    stdin_data: Option<Vec<u8>>,
) -> Result<Option<String>, String> {
    if args.is_empty() {
        return show_overview();
    }

    let name = &args[0];

    if name == "review" {
        return system_review::dispatch(&args[1..]);
    }

    // Top-level help / version flags. Match what every Unix CLI does so
    // muscle memory works: bare `yu --help` / `yu help` is the same
    // overview as bare `yu`; `yu help <topic>` drills into one
    // primitive/app; `yu --version` prints just the version envelope.
    match name.as_str() {
        "--help" | "-h" => {
            if args.len() >= 2 {
                return show_help_for(&args[1]);
            }
            return show_overview();
        }
        "help" => {
            if args.len() >= 2 {
                return show_help_for(&args[1]);
            }
            return show_overview();
        }
        "--version" | "-v" | "-V" => {
            return Ok(Some(json!({"name": "yu", "version": VERSION}).to_string()));
        }
        _ => {}
    }

    // Hidden bridge for bundled app runtimes. This is intentionally not a
    // user-facing CLI namespace; interactive permissions are mediated by the
    // Agent UX, while apps only need an internal capability check.
    if name == "__policy" {
        let command = args
            .get(1)
            .ok_or_else(|| "internal policy command required".to_string())?;
        let value = perms::run(command, &args[2..])?;
        return Ok(Some(value.to_string()));
    }

    if name == "__app_event" {
        if args.len() != 2 || args[1] != "publish" {
            return Err("App event bridge requires `publish` with bounded stdin".into());
        }
        let mut request =
            parse_internal_request_object(stdin_data.as_deref(), 20 * 1024, "App event")?;
        let session = session_or_host();
        request.insert("session".into(), json!(session));
        let value = request_wire_yuosd(Command::SystemAppEventPublish, Value::Object(request))?;
        return Ok(Some(value.to_string()));
    }
    if name == "__app_call" {
        if args.len() != 1 {
            return Err("App call bridge takes its request on bounded stdin".into());
        }
        let mut request =
            parse_internal_request_object(stdin_data.as_deref(), 256 * 1024, "App call")?;
        let session = session_or_host();
        request.insert("session".into(), json!(session));
        let value = request_wire_yuosd(Command::SystemAppCall, Value::Object(request))?;
        return Ok(Some(value.to_string()));
    }
    if name == "__calendar_invitation" {
        if args.len() != 1 {
            return Err("Calendar invitation bridge takes its request on bounded stdin".into());
        }
        let mut request =
            parse_internal_request_object(stdin_data.as_deref(), 256 * 1024, "Calendar invitation")?;
        request.insert("session".into(), json!(session_or_host()));
        let value = request_wire_yuosd(Command::SystemCalendarInvitation, Value::Object(request))?;
        return Ok(Some(value.to_string()));
    }
    if name == "__calendar_write" {
        if args.len() != 1 {
            return Err("Calendar write bridge takes its request on bounded stdin".into());
        }
        let mut request =
            parse_internal_request_object(stdin_data.as_deref(), 64 * 1024, "Calendar write")?;
        request.insert("session".into(), json!(session_or_host()));
        let value = request_wire_yuosd(Command::SystemCalendarWrite, Value::Object(request))?;
        return Ok(Some(value.to_string()));
    }
    if name == "__channel" {
        if args.len() != 2 || args[1] != "control" {
            return Err("channel bridge requires `control` with bounded stdin".into());
        }
        let mut request =
            parse_internal_request_object(stdin_data.as_deref(), 20 * 1024, "channel control")?;
        let session = session_or_host();
        request.insert("session".into(), json!(session));
        let value = request_wire_yuosd(Command::SystemChannelControl, Value::Object(request))?;
        return Ok(Some(value.to_string()));
    }
    if name == "channels" {
        if args.len() == 3 && matches!(args[1].as_str(), "status" | "stop") {
            let value = request_wire_yuosd(
                Command::ChannelManage,
                json!({"platform":args[2],"action":args[1]}),
            )?;
            return Ok(Some(value.to_string()));
        }
        if args.len() != 3 || args[1] != "configure" {
            return Err("usage: yu channels configure <discord|telegram|slack|whatsapp> with account_id, channel_id, sender_id and trigger_id JSON on stdin".into());
        }
        let mut request =
            parse_internal_request_object(stdin_data.as_deref(), 4096, "channel configuration")?;
        if request.contains_key("platform") {
            return Err("select the channel only in argv".into());
        }
        request.insert("platform".into(), json!(args[2]));
        let value = request_with_scheduler_consent(Command::ChannelConfigure, Value::Object(request))?;
        return Ok(Some(value.to_string()));
    }

    if name == "package-transactions" {
        let (command, params) = match &args[1..] {
            [] => (Command::SystemPackageStatus, json!({})),
            [id] => (Command::SystemPackageStatus, json!({"request_id": id})),
            [flag, id] if flag == "--invocation" =>
                (Command::SystemPackageStatus, json!({"invocation_id": id})),
            [flag, id] if flag == "--recover" =>
                (Command::SystemPackageRecover, json!({"request_id": id})),
            _ => return Err("usage: yu package-transactions [request-id | --invocation invocation-id | --recover request-id]".into()),
        };
        let value = request_wire_yuosd(command, params)?;
        return Ok(Some(value.to_string()));
    }

    if name == "lifecycle" {
        // Closed here, valid or not: never offered to an App of the same name, never retried.
        let request = crate::yuosd::wire::requests::ComponentRetire::from_cli(&args[1..])?;
        let params = serde_json::to_value(&request).map_err(|error| error.to_string())?;
        let value = request_wire_yuosd(Command::SystemComponentRetire, params)?;
        return Ok(Some(value.to_string()));
    }

    if name == "__package_intent" {
        let value = crate::yuosd::packages::intent::cli(&args[1..])?;
        return Ok(Some(value.to_string()));
    }

    if name == "__package_query" {
        let params = crate::yuosd::packages::query::cli(&args[1..])?;
        let value = request_wire_yuosd(Command::SystemPackageQuery, params)?;
        return Ok(Some(value.to_string()));
    }

    if name == "__process_snapshot" {
        let params = crate::yuosd::process::cli_snapshot(&args[1..])?;
        let value = request_wire_yuosd(Command::SystemProcessSnapshot, params)?;
        return Ok(Some(value.to_string()));
    }

    if name == "__process_signal" {
        let params = crate::yuosd::process::cli_signal(&args[1..])?;
        let value = request_wire_yuosd(Command::SystemProcessSignal, params)?;
        return Ok(Some(value.to_string()));
    }

    if name == "__package" {
        let package_args = if args.get(1).map(String::as_str) == Some("--retained") {
            &args[2..]
        } else {
            &args[1..]
        };
        let action = args
            .get(if args.get(1).map(String::as_str) == Some("--retained") {
                2
            } else {
                1
            })
            .ok_or_else(|| "internal package command required".to_string())?;
        if matches!(action.as_str(), "install-packages" | "ensure-packages") {
            if !(2..=129).contains(&package_args.len()) {
                return Err("internal package batch requires 1..128 packages".into());
            }
            for package in &package_args[1..] {
                crate::yuosd::packages::validate_package_name(package)?;
            }
            let session = session_or_host();
            let value = crate::yuosd::packages::request_control(json!({
                "session": session, "action": action, "packages": &package_args[1..],
            }))?;
            return Ok(Some(value.to_string()));
        }
        if package_args.len() > 3 {
            return Err("internal package control accepts only action, package and version".into());
        }
        let package = package_args.get(1).cloned();
        let version = package_args.get(2).cloned();
        if let Some(package) = package.as_deref() {
            crate::yuosd::packages::validate_package_name(package)?;
        }
        if let Some(version) = version.as_deref() {
            crate::yuosd::packages::validate_version(version)?;
        }
        let session = session_or_host();
        let value = crate::yuosd::packages::request_control(json!({
            "session": session,
            "action": action,
            "package": package,
            "version": version,
        }))?;
        return Ok(Some(value.to_string()));
    }

    // The Dock and Launchpad start Yu OS Apps directly, after asking this.
    if name == "__app-damaged" {
        let app = args.get(1).and_then(|id| apps::find(&apps_dir(), id));
        let damaged = app.is_some_and(|app| app_commands::tell_if_damaged(&app));
        return Ok(Some(json!({ "damaged": damaged }).to_string()));
    }

    if name == "__error-notify" {
        let title = args
            .get(1)
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "System Error".to_string());
        let body = args.get(2).cloned().unwrap_or_default();
        // The Shell already showed this one; it only needs to be kept.
        let silent = args.get(3).is_some_and(|arg| arg == "--silent");
        if !body.trim().is_empty() {
            let _ = request_yuosd(
                Command::NotificationPublish,
                json!({
                    "source": "system",
                    "kind": "system.error",
                    "severity": "error",
                    "title": title,
                    "body": body,
                    "delivery_policy": if silent { "activity" } else { "immediate" },
                }),
            );
        }
        return Ok(Some(json!({"ok": true}).to_string()));
    }

    if name == "__notification-history" {
        let mut page = request_yuosd(
            Command::NotificationList,
            json!({
                "include_dismissed": true,
                "limit": crate::notifications::MAX_LIST_LIMIT,
            }),
        )?;
        let mut records: Vec<crate::notifications::Notification> =
            serde_json::from_value(page["notifications"].take())
                .map_err(|error| format!("invalid notification history: {error}"))?;
        // Agent activity never popped up and stays in the Agent Inbox.
        records.retain(|record| {
            record.delivery_policy == crate::notifications::DeliveryPolicy::Immediate
                || !record.is_agent()
        });
        // The list is ordered by last change, and reading a record changes it.
        records.sort_by_key(|record| std::cmp::Reverse(record.created_at_ms));
        let rows: Vec<Value> = records
            .iter()
            .take(100)
            .map(|record| {
                json!({
                    "appName": record.app_name(),
                    "summary": record.title,
                    "body": record.body,
                    "time": record.created_at_ms,
                })
            })
            .collect();
        return Ok(Some(json!(rows).to_string()));
    }

    if name == "__notifications" {
        if args.len() != 5
            || args[1] != "request"
            || args[2] != "--request-stdin"
            || args[3] != "--deadline"
        {
            return Err("internal notification bridge requires `request --request-stdin --deadline <unix-ms>`".into());
        }
        let request = parse_internal_request_object(stdin_data.as_deref(), 20_000, "notification")?;
        let deadline = args[4]
            .parse::<u64>()
            .map_err(|_| "invalid notification deadline")?;
        let session = session_or_host();
        let value = request_wire_yuosd(
            Command::SystemNotificationControl,
            json!({"session": session, "deadline_unix_ms": deadline, "request": request}),
        )?;
        return Ok(Some(value.to_string()));
    }

    if name == "__gui_notifications" {
        if args.len() != 2 || args[1] != "--request-stdin" {
            return Err("GUI notifications bridge requires --request-stdin".into());
        }
        let params =
            parse_internal_request_object(stdin_data.as_deref(), 768 * 1024, "GUI notifications")?;
        let value = crate::yuosd::notifications::gui::cli(params)?;
        return Ok(Some(value.to_string()));
    }

    if name == "__notification-wait" {
        if args.len() != 1 {
            return Err("notification wait takes no arguments".into());
        }
        while request_gui_resource(Command::GuiNotificationWait, json!({}))?["ready"] != true {}
        return Ok(None);
    }

    if name == "__gui-confirm-owner" {
        if args.len() != 2 || args[1] != "--request-stdin" {
            return Err("confirming the owner requires --request-stdin".into());
        }
        let mut params =
            parse_internal_request_object(stdin_data.as_deref(), 4096, "owner confirmation")?;
        params.insert("session".into(), json!(session_or_host()));
        let value = request_gui_resource(Command::GuiOwnerConfirm, Value::Object(params))?;
        return Ok(Some(value.to_string()));
    }

    if name == "__gui-file-picker" {
        if args.len() != 3 || args[2] != "--request-stdin" {
            return Err("GUI file picker requires open|status|cancel --request-stdin".into());
        }
        let params = parse_internal_request_object(stdin_data.as_deref(), 4096, "GUI file picker")?;
        let value = crate::yuosd::gui::file_picker::cli(&args[1], params)?;
        return Ok(Some(value.to_string()));
    }

    if name == "__gui-capture" {
        if args.len() != 3 || args[2] != "--request-stdin" {
            return Err(
                "GUI Capture bridge requires `request|status|cancel --request-stdin`".into(),
            );
        }
        let params = parse_internal_request_object(stdin_data.as_deref(), 4096, "GUI Capture")?;
        let value = crate::yuosd::capture::gui::cli(&args[1], params)?;
        return Ok(Some(value.to_string()));
    }

    if name == "__capture" {
        if args.len() != 3 || args[1] != "screenshot" || args[2] != "--request-stdin" {
            return Err("internal capture bridge requires `screenshot --request-stdin`".into());
        }
        let request = parse_internal_request_object(stdin_data.as_deref(), 8192, "capture")?;
        let session = session_or_host();
        let value = request_wire_yuosd(
            Command::SystemScreenshotCapture,
            json!({"session": session, "request": request}),
        )?;
        return Ok(Some(value.to_string()));
    }

    if name == "__desktop" || args == ["ai", "settings"] {
        let desktop = if name == "__desktop" {
            parse_desktop_bridge_args(args)?
        } else {
            DesktopBridgeArgs {
                action: "launch".into(),
                identifier: None,
                app_id: Some("com.yuos.Settings".into()),
                workspace: None,
                uris: vec!["settings://applications".into()],
            }
        };
        let session = session_or_host();
        let value = request_yuosd(
            Command::SystemDesktopControl,
            json!({
                "session": session,
                "action": desktop.action,
                "identifier": desktop.identifier,
                "app_id": desktop.app_id,
                "workspace": desktop.workspace,
                "uris": desktop.uris,
            }),
        )?;
        return Ok(Some(value.to_string()));
    }

    if name == "__desktop-widget" {
        let session = session_or_host();
        let value = match args {
            [_, action] if action == "catalog" => request_yuosd(
                Command::SystemDesktopWidgetCatalog,
                json!({"session": session}),
            )?,
            [_, action, app_id, widget_id] if action == "call" => {
                let mut request =
                    parse_internal_request_object(stdin_data.as_deref(), 128 * 1024, "widget")?;
                let action_id = request.remove("action_id");
                let arguments = request.remove("arguments").unwrap_or_else(|| json!({}));
                let open_uri = request.remove("open_uri");
                let open_home = request.remove("open_home").unwrap_or(json!(false));
                if !request.is_empty() {
                    return Err("internal widget request contains an unknown field".into());
                }
                if open_uri.as_ref().is_some_and(|uri| !uri.is_string()) || !open_home.is_boolean()
                {
                    return Err("internal widget link request has invalid fields".into());
                }
                request_yuosd(
                    Command::SystemDesktopWidgetCall,
                    json!({
                        "session": session,
                        "app_id": app_id,
                        "widget_id": widget_id,
                        "action_id": action_id,
                        "open_uri": open_uri,
                        "open_home": open_home,
                        "arguments": arguments,
                    }),
                )?
            }
            _ => return Err("usage: yu __desktop-widget catalog|call APP_ID WIDGET_ID".into()),
        };
        return Ok(Some(value.to_string()));
    }

    if name == "__desktop-menu" {
        let session = session_or_host();
        let params = match args {
            [_, action, target] if matches!(action.as_str(), "request" | "run" | "activate") => {
                json!({"session": session, "action": action, "app_id": target})
            }
            [_, action, review] if matches!(action.as_str(), "complete" | "cancel") => {
                json!({"session": session, "action": action, "review_id": review})
            }
            _ => return Err(
                "expected __desktop-menu run|activate|request APP_ID or complete|cancel REVIEW_ID"
                    .into(),
            ),
        };
        return Ok(Some(
            request_wire_yuosd(Command::GuiDesktopLaunch, params)?.to_string(),
        ));
    }

    if name == "__desktop-events" {
        if args.len() != 1 || env::var("YUOS_APP_GUI").as_deref() != Ok("1") {
            return Err("desktop events require a managed GUI and take no arguments".into());
        }
        #[cfg(target_os = "linux")]
        {
            crate::yuosd::client::desktop_events()?;
            return Ok(None);
        }
        #[cfg(not(target_os = "linux"))]
        return Err("desktop events require Linux".into());
    }

    if name == "__desktop-lock" {
        if args.len() != 1 {
            return Err("desktop lock takes no arguments".into());
        }
        let session = session_or_host();
        let value = request_wire_yuosd(Command::GuiDesktopLock, json!({"session": session}))?;
        return Ok(Some(value.to_string()));
    }

    if name == "__desktop-unlock" {
        let sub = args.get(1).map(String::as_str).unwrap_or("");
        let value = match sub {
            "list" => request_wire_yuosd(Command::SystemUnlockDevices, json!({"action": "list"}))?,
            "pair" => {
                let device_id = args.get(2).ok_or(
                    "usage: yu __desktop-unlock pair <device_id> <label> <public_key_hex>",
                )?;
                let label = args.get(3).ok_or(
                    "usage: yu __desktop-unlock pair <device_id> <label> <public_key_hex>",
                )?;
                let public_key_hex = args.get(4).ok_or(
                    "usage: yu __desktop-unlock pair <device_id> <label> <public_key_hex>",
                )?;
                request_wire_yuosd(
                    Command::SystemUnlockDevices,
                    json!({"action": "pair", "device_id": device_id, "label": label, "public_key_hex": public_key_hex}),
                )?
            }
            "unpair" => {
                let device_id = args
                    .get(2)
                    .ok_or("usage: yu __desktop-unlock unpair <device_id>")?;
                request_wire_yuosd(
                    Command::SystemUnlockDevices,
                    json!({"action": "unpair", "device_id": device_id}),
                )?
            }
            "challenge" => {
                let mut payload = serde_json::Map::new();
                let mut i = 2;
                while i < args.len() {
                    match args[i].as_str() {
                        "--device" if i + 1 < args.len() => {
                            payload.insert("device_id".into(), json!(args[i + 1]));
                            i += 2;
                        }
                        "--reason" if i + 1 < args.len() => {
                            payload.insert("reason".into(), json!(args[i + 1]));
                            i += 2;
                        }
                        "--ttl" if i + 1 < args.len() => {
                            let ttl: u64 = args[i + 1].parse().map_err(|_| "invalid --ttl")?;
                            payload.insert("ttl_secs".into(), json!(ttl));
                            i += 2;
                        }
                        other => return Err(format!("unknown argument: {other}")),
                    }
                }
                request_wire_yuosd(Command::SystemUnlockChallenge, Value::Object(payload))?
            }
            "verify" => {
                let challenge_id = args.get(2).ok_or(
                    "usage: yu __desktop-unlock verify <challenge_id> <device_id> <signature_hex>",
                )?;
                let device_id = args.get(3).ok_or(
                    "usage: yu __desktop-unlock verify <challenge_id> <device_id> <signature_hex>",
                )?;
                let signature_hex = args.get(4).ok_or(
                    "usage: yu __desktop-unlock verify <challenge_id> <device_id> <signature_hex>",
                )?;
                request_wire_yuosd(
                    Command::SystemUnlockVerify,
                    json!({"challenge_id": challenge_id, "device_id": device_id, "signature_hex": signature_hex}),
                )?
            }
            _ => {
                return Err(
                    "usage: yu __desktop-unlock <list|pair|unpair|challenge|verify> ...".into(),
                );
            }
        };
        return Ok(Some(value.to_string()));
    }

    if name == "__system-settings" {
        let [_, action] = args else {
            return Err("system settings require one closed action".into());
        };
        let session = session_or_host();
        let mut params = if action == "--request-stdin" {
            parse_internal_request_object(stdin_data.as_deref(), 4096, "account settings")?
        } else {
            json!({"action": action}).as_object().unwrap().clone()
        };
        params.insert("session".into(), json!(session));
        let value = request_gui_resource(Command::GuiSystemSettings, Value::Object(params))?;
        return Ok(Some(value.to_string()));
    }

    if name == "__app-permissions" {
        let args = &args[1..];
        if args.len() != 1 {
            return Err("internal App permission command requires one JSON request".into());
        }
        let mut params: serde_json::Value = serde_json::from_str(&args[0])
            .map_err(|error| format!("invalid App permission request: {error}"))?;
        if !params.is_object() || params.get("session").is_some() {
            return Err(
                "App permission request must be an object without caller-supplied session".into(),
            );
        }
        params["session"] = json!(session_or_host());
        return Ok(Some(
            request_yuosd(Command::SystemAppPermissions, params)?.to_string(),
        ));
    }

    if name == "__workspace" {
        let args = &args[1..];
        let request = if args == ["--request-stdin"] {
            Value::Object(parse_internal_request_object(
                stdin_data.as_deref(),
                256 * 1024,
                "Workspace",
            )?)
        } else if args.len() == 1 {
            let parsed: serde_json::Value = serde_json::from_str(&args[0])
                .map_err(|error| format!("invalid Workspace request: {error}"))?;
            if !parsed.is_object() {
                return Err("Workspace request must be a JSON object".into());
            }
            parsed
        } else {
            return Err("internal Workspace command requires one JSON request".into());
        };
        let params = json!({"session": session_or_host(), "request": request});
        return Ok(Some(
            request_wire_yuosd(Command::SystemWorkspaceControl, params)?.to_string(),
        ));
    }

    if name == "__browser" {
        if args.len() != 3 || args[1] != "request" || args[2] != "--request-stdin" {
            return Err("internal browser bridge requires `request --request-stdin`".to_string());
        }
        let mut request = parse_browser_bridge_request(stdin_data.as_deref())?;
        let session = session_or_host();
        request.insert("session".to_string(), Value::String(session));
        let value = match request.get("action").and_then(Value::as_str) {
            Some("render") => {
                request.remove("action");
                request_wire_yuosd(Command::SystemBrowserRender, Value::Object(request))?
            }
            Some("search") => {
                request.remove("action");
                request_wire_yuosd(Command::SystemBrowserSearch, Value::Object(request))?
            }
            _ => request_browser_yuosd(Value::Object(request))?,
        };
        return Ok(Some(value.to_string()));
    }

    if name == "__clipboard" {
        let action = args
            .get(1)
            .ok_or_else(|| "internal clipboard command required".to_string())?;
        let session = session_or_host();
        let mut mime = None;
        let mut source = None;
        let mut primary = false;
        let mut confirm = false;
        let mut index = 2;
        while index < args.len() {
            match args[index].as_str() {
                "--primary" if !primary => {
                    primary = true;
                    index += 1;
                }
                "--confirm" if !confirm => {
                    confirm = true;
                    index += 1;
                }
                "--mime" | "--source" => {
                    let value = args
                        .get(index + 1)
                        .ok_or_else(|| format!("{} requires a value", args[index]))?
                        .clone();
                    if args[index] == "--mime" {
                        mime = Some(value);
                    } else {
                        source = Some(value);
                    }
                    index += 2;
                }
                other => return Err(format!("unknown internal clipboard flag: {other}")),
            }
        }
        let value = request_yuosd(
            Command::SystemClipboardControl,
            json!({
                "session": session,
                "action": action,
                "mime": mime,
                "source": source,
                "primary": primary,
                "confirm": confirm,
            }),
        )?;
        return Ok(Some(value.to_string()));
    }

    // "app" namespace → route to declared app runtimes
    if name == "app" {
        return dispatch_app(&args[1..], stdin_data);
    }
    if name == "ai" && args.get(1).is_some_and(|command| command == "infer") {
        crate::config::current_snapshot().ensure_valid()?;
        return crate::ai::inference::cli(&args[2..], stdin_data.as_deref())
            .map(|value| Some(value.to_string()));
    }
    if name == "ai" && args == ["ai", "chat", "--request-stdin"] {
        crate::config::current_snapshot().ensure_valid()?;
        return crate::ai::chat::structured_cmd(stdin_data.as_deref())
            .map(|value| Some(value.to_string()));
    }

    // Built-in OS primitives
    match name.as_str() {
        "open" => {
            if args.len() <= 1 || matches!(args[1].as_str(), "--list" | "list") {
                return crate::apps::desktop_index::run("list", &[])
                    .map(|value| Some(value.to_string()));
            }
            if matches!(args[1].as_str(), "--asked" | "--heard") {
                use crate::agent::runtime::semantic_router::{asked_app, heard_app};
                let speech = args.get(2).map(String::as_str).unwrap_or_default();
                let app = if args[1] == "--asked" { asked_app(speech) } else { heard_app(speech) };
                let Some(app) = app else {
                    return Ok(Some(json!({"status": "none"}).to_string()));
                };
                return crate::apps::desktop_index::run("open", &[app])
                    .map(|value| Some(value.to_string()));
            }
            crate::apps::desktop_index::run("open", &args[1..]).map(|value| Some(value.to_string()))
        }
        "activity" => dispatch_builtin(args, "activity", crate::activity::run),
        "workspace" => dispatch_builtin(args, "workspace", crate::workspaces::cli::run),
        "share" => dispatch_builtin(args, "share", crate::nearby::run),
        "cloud" => dispatch_builtin(args, "cloud", crate::cloud::run),
        "object" => dispatch_builtin(args, "object", object_commands::run),
        "operation" => dispatch_builtin(args, "operation", operation_commands::run),
        "sys" => dispatch_builtin(args, "sys", sysinfo::run),
        "service" => dispatch_builtin(args, "service", service::run),
        "checkpoint" => dispatch_builtin(args, "checkpoint", checkpoint::run),
        "credential" => dispatch_builtin(args, "credential", credential::run),
        "cron" => dispatch_builtin(args, "cron", run_cron),
        "triggers" => dispatch_builtin(args, "triggers", run_triggers),
        "ai" => dispatch_builtin(args, "ai", ai::run),
        "agent" => dispatch_agent(args),
        "model" => dispatch_builtin(args, "model", model::run),
        "engine" => dispatch_builtin(args, "engine", engine_pkg::run),
        "provenance" => dispatch_builtin(args, "provenance", app_commands::provenance_cmd),
        _ => {
            // Check if user forgot "app" prefix — helpful error
            let apps_dir = apps_dir();
            // "Did you mean `yu app <name>`?" — a diagnostic, not a
            // dispatch. Quarantined installs should still produce the
            // helpful hint rather than a bare "unknown command".
            if apps::direct_owner_frontend() && apps::find(&apps_dir, name.as_str()).is_some() {
                Err(format!(
                    "'{name}' is an app, not an OS primitive. Use: yu app {name} <command>"
                ))
            } else {
                let builtins: Vec<&str> = builtin_apps().iter().map(|(n, _, _)| *n).collect();
                Err(format!(
                    "unknown command: {name}. OS primitives: {builtins:?}. For apps: yu app"
                ))
            }
        }
    }
}

fn run_app_command(
    app_name: &str,
    command: &str,
    args: &[String],
    app: &apps::App,
    stdin_data: Option<Vec<u8>>,
) -> Result<Option<String>, String> {
    let start = Instant::now();
    let audit = audit_path();
    let data = data_dir();
    let apps = apps_dir().to_string_lossy().to_string();

    // One verified snapshot drives both the capability decision and
    // the bytes that execute. `require_runnable` already re-asserted it
    // against the current trust store immediately before this call.
    let launch = match app
        .require_verified()
        .and_then(|pkg| bridge::AppLaunch::new(std::sync::Arc::clone(pkg)))
    {
        Ok(launch) => launch,
        Err(reason) => {
            audit::log_entry(
                &audit,
                app_name,
                command,
                args,
                start,
                "error",
                Some(&reason),
            );
            return Err(reason);
        }
    };
    let result = bridge::run_app_with_stdin(&launch, command, args, &data, &apps, stdin_data);

    match result {
        Ok(output) => {
            let mut status = "ok";
            let err_string;
            let mut error_msg: Option<&str> = None;

            // Check if the output contains an error key
            if let Some(ref s) = output {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(s) {
                    if let Some(e) = v["error"].as_str() {
                        status = "error";
                        err_string = e.to_string();
                        error_msg = Some(&err_string);
                    }
                }
            }

            audit::log_entry(&audit, app_name, command, args, start, status, error_msg);
            Ok(output)
        }
        Err(e) => {
            audit::log_entry(&audit, app_name, command, args, start, "error", Some(&e));
            // Enrich error with recovery hints for agents. The envelope
            // is returned as `Err` (not `Ok`) so the exit code stays
            // non-zero — main.rs already re-parses Err strings that
            // happen to be JSON objects and surfaces their fields
            // verbatim, so downstream JSON consumers still get the
            // recovery payload.
            if let Some(recovery) = recovery_hint(&e) {
                let mut err_output = json!({
                    "error": e,
                    "recovery": recovery,
                });
                if let Some(code) = error_code_from_hint(&e) {
                    err_output["code"] = json!(code);
                }
                Err(err_output.to_string())
            } else {
                Err(e)
            }
        }
    }
}

/// Dispatch a human `yu app <id> <command>` that names an MCP tool rather
/// than an explicitly declared ordinary operation, or a Mail mailbox
/// command whose exact MCP twin must run through its Root-owned Host.
///
/// The command names one MCP tool by the fixed `<app_id>.<command>`
/// convention. The exact tool, the CLI-bound arguments and the caller's
/// authenticated identity are handed to the daemon-owned
/// `AppServiceManager` over the `Access::User` `app_service.cli_call`
/// route — the App's declared MCP handler runs there, never `main.py`,
/// never an unbrokered local child, and never as a Task Host. This is a
/// declaration-based selection, not a runtime fallback: an MCP call never
/// falls back to operations/main.py on any error.
fn run_app_mcp_command(
    app_name: &str,
    command: &str,
    args: &[String],
    app: &apps::App,
    stdin_data: Option<Vec<u8>>,
) -> Result<Option<String>, String> {
    let start = Instant::now();
    let audit = audit_path();
    let audit_args = mcp_audit_projection(args);

    let tool = apps::mcp_tool_for_command(&app.manifest, command)?;
    let tool_name = tool.name.clone();

    let arguments = bind_mcp_command_arguments(&app.manifest, command, args, stdin_data.as_deref())
        .map_err(|error| format!("yu app {app_name} {command}: {error}"))?;

    let request = crate::yuosd::protocol::Request::build(
        Command::AppServiceCliCall,
        json!({
            "app_id": app_name,
            "tool": tool_name,
            "arguments": arguments,
        }),
    );
    let response =
        crate::yuosd::client::request_blocking(crate::paths::yuosd_socket_path(), request)?;
    if response.ok {
        let result = response
            .result
            .ok_or_else(|| "yuosd app_service.cli_call response had no result".to_string())?;
        let rendered = render_call_tool_result(&result);
        let status = if rendered.is_err() { "error" } else { "ok" };
        let error_msg = rendered.as_ref().err().map(String::as_str);
        audit::log_entry(
            &audit,
            app_name,
            command,
            &audit_args,
            start,
            status,
            error_msg,
        );
        rendered
    } else {
        // Preserve the typed broker error category and any peer-only data
        // (e.g. the approval request ids an App launch is waiting on).
        let error = response
            .error
            .ok_or_else(|| "yuosd app_service.cli_call request failed".to_string())?;
        audit::log_entry(
            &audit,
            app_name,
            command,
            &audit_args,
            start,
            "error",
            Some(&error.message),
        );
        let mut payload = json!({ "error": error.message, "code": error.code });
        if let Some(data) = error.data {
            payload["data"] = data;
        }
        Err(payload.to_string())
    }
}

fn bind_mcp_command_arguments(
    manifest: &caps::manifest::Manifest,
    command: &str,
    args: &[String],
    stdin_data: Option<&[u8]>,
) -> Result<Value, String> {
    use crate::yuosd::wire::bounded::{APP_ARGS_STDIN_MAX_BYTES, McpArguments};

    let tool = apps::mcp_tool_for_command(manifest, command)?;
    let json_requested = args
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--args-stdin");
    let supplied = if json_requested {
        if args != ["--args-stdin"] {
            return Err("--args-stdin is mutually exclusive with other tool arguments".into());
        }
        let bytes = stdin_data.ok_or("--args-stdin requires a JSON object on stdin")?;
        if bytes.len() > APP_ARGS_STDIN_MAX_BYTES {
            return Err(format!(
                "MCP arguments exceed the {APP_ARGS_STDIN_MAX_BYTES}-byte limit"
            ));
        }
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| format!("invalid --args-stdin JSON: {error}"))?;
        value
            .as_object()
            .ok_or("--args-stdin requires a JSON object")?
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    } else {
        if stdin_data.is_some() || mcp_stdin_requested(args) {
            return Err("MCP tools reject raw --stdin; use --args-stdin with a JSON object".into());
        }
        // A CLI operation backed by an MCP twin keeps the operation's flag
        // syntax. The resulting values still pass the MCP tool's validation.
        let declarations = manifest
            .operations
            .get(command)
            .map_or(tool.args.as_slice(), |operation| operation.args.as_slice());
        caps::args::bind_supplied_cli_args(declarations, args)?
    };
    // Same defaults, required/conditional fields and choices as daemon MCP
    // preparation. Paths and all authority are still derived by the daemon.
    let bound = manifest
        .resolve_mcp_tool_args(&tool.name, &supplied)
        .map_err(|error| error.to_string())?;
    let arguments = Value::Object(bound.into_iter().collect());
    McpArguments::parse(arguments.clone()).map_err(str::to_string)?;
    Ok(arguments)
}

fn mcp_audit_projection(args: &[String]) -> Vec<String> {
    vec![
        format!("arg_count={}", args.len()),
        format!(
            "arg_bytes={}",
            args.iter().map(|argument| argument.len()).sum::<usize>()
        ),
    ]
}

/// Whether the pre-`--` option region requests top-level `--stdin`.
fn mcp_stdin_requested(args: &[String]) -> bool {
    args.iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--stdin")
}

/// Render a daemon-returned MCP `CallToolResult` for the terminal.
///
/// A structured result prints its structured value as JSON — the App
/// service always mirrors it into a text content block as canonical JSON,
/// so the text carries the structured value even though the broker result
/// type only models `content` + `isError`. A plain-text result prints its
/// text. `isError` produces a nonzero CLI error carrying the server's
/// text, never success-shaped output.
fn render_call_tool_result(result: &Value) -> Result<Option<String>, String> {
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let text = result
        .get("content")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|item| item.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();

    if is_error {
        return Err(if text.is_empty() {
            "App tool call reported an error".to_string()
        } else {
            text
        });
    }
    // Prefer an explicit structured value when present, otherwise the text
    // content (which the App service fills with canonical JSON for structured
    // results and with plain text otherwise).
    if let Some(structured) = result.get("structuredContent") {
        if !structured.is_null() {
            return Ok(Some(structured.to_string()));
        }
    }
    if text.is_empty() {
        return Ok(None);
    }
    Ok(Some(text))
}

/// `yu app <name> <desktop.exec> [files...]` — launch an app's desktop
/// GUI surface. The App draws its own window in any toolkit; the
/// authenticated Root Host owns launch authority, capability review and
/// checked lifetime independently of an AI request.
fn launch_app_gui(
    app_name: &str,
    gui_entry: Option<&str>,
    exec: &str,
    files: &[String],
    app: &apps::App,
) -> Result<Option<String>, String> {
    let start = Instant::now();
    let audit = audit_path();
    let audit_args = mcp_audit_projection(files);
    let data = data_dir();
    let apps = apps_dir().to_string_lossy().to_string();

    let package = app.require_verified()?;
    #[cfg(target_os = "linux")]
    {
        use std::ffi::OsStr;
        use yuos_display_control::wire::{MENU_LAUNCH_DIGEST, MENU_LAUNCH_PUBLISHER};
        let digest = env::var_os(MENU_LAUNCH_DIGEST);
        let publisher = env::var_os(MENU_LAUNCH_PUBLISHER);
        if digest.is_some() || publisher.is_some() {
            let verified_publisher = match package.source() {
                crate::provenance::TrustSource::Publisher { key_id } => Some(OsStr::new(key_id)),
                _ => None,
            };
            if digest.as_deref() != Some(OsStr::new(package.content_digest()))
                || publisher.is_none()
                || publisher.as_deref() != verified_publisher
            {
                return Err("the signed desktop launch target changed; select it again".into());
            }
        }
    }
    let launch = bridge::AppLaunch::new(std::sync::Arc::clone(package))?;
    let command = match gui_entry {
        Some(name) => format!("--gui:{name}"),
        None => exec.to_string(),
    };
    match bridge::launch_gui_entry(&launch, gui_entry, exec, files, &data, &apps) {
        Ok(()) => {
            audit::log_entry(&audit, app_name, &command, &audit_args, start, "ok", None);
            Ok(None)
        }
        Err(e) => {
            audit::log_entry(
                &audit,
                app_name,
                &command,
                &audit_args,
                start,
                "error",
                Some("gui_launch_failed"),
            );
            Err(e)
        }
    }
}

/// Suggest recovery actions for common errors.
/// Agent-native: humans debug by intuition, agents need explicit guidance.
fn recovery_hint(error: &str) -> Option<serde_json::Value> {
    let err_lower = error.to_lowercase();

    if err_lower.contains("permission denied") || err_lower.contains("eperm") {
        return Some(json!({
            "hint": "Permission denied. Check file permissions.",
            "try": ["yu app exec run 'ls -la <path>'", "yu app exec run 'chmod +rw <path>'"],
        }));
    }
    if err_lower.contains("no such file")
        || err_lower.contains("enoent")
        || err_lower.contains("not found")
    {
        return Some(json!({
            "hint": "File or command not found. Verify the path exists.",
            "try": ["yu app fs ls <parent-directory>", "yu app exec which <command>"],
        }));
    }
    if err_lower.contains("no space left") || err_lower.contains("enospc") {
        return Some(json!({
            "hint": "Disk full. Free space before retrying.",
            "try": ["yu sys resources", "yu app exec run 'du -sh $HOME/* | sort -rh | head'"],
        }));
    }
    if err_lower.contains("connection refused") || err_lower.contains("econnrefused") {
        return Some(json!({
            "hint": "Connection refused. The target service may not be running.",
            "try": ["yu service list", "yu service start <service-name>"],
        }));
    }
    if err_lower.contains("timed out") || err_lower.contains("timeout") {
        return Some(json!({
            "hint": "Operation timed out. Consider increasing timeout or checking if the service is responsive.",
            "try": ["yu proc list", "yu sys resources"],
        }));
    }
    if err_lower.contains("already running")
        || err_lower.contains("address already in use")
        || err_lower.contains("eaddrinuse")
    {
        return Some(json!({
            "hint": "Port/resource already in use. Another process may be occupying it.",
            "try": ["yu proc list", "yu app exec run 'lsof -i :<port>'"],
        }));
    }
    if err_lower.contains("out of memory")
        || err_lower.contains("enomem")
        || err_lower.contains("oom")
    {
        return Some(json!({
            "hint": "Out of memory. Reduce workload or increase memory limits.",
            "try": ["yu sys resources", "yu proc list"],
        }));
    }

    None
}

/// Map an error message to a standard error code by inspecting well-known
/// substrings.  Returns `None` when the message doesn't match any pattern.
fn error_code_from_hint(error: &str) -> Option<&'static str> {
    let err_lower = error.to_lowercase();
    if err_lower.contains("permission denied") || err_lower.contains("eperm") {
        Some(crate::errors::IO_PERMISSION_DENIED)
    } else if err_lower.contains("no such file")
        || err_lower.contains("not found")
        || err_lower.contains("enoent")
    {
        Some(crate::errors::IO_FILE_NOT_FOUND)
    } else if err_lower.contains("no space left") || err_lower.contains("enospc") {
        Some(crate::errors::IO_DISK_FULL)
    } else if err_lower.contains("connection refused") || err_lower.contains("econnrefused") {
        Some(crate::errors::IO_CONNECTION_REFUSED)
    } else if err_lower.contains("timed out") || err_lower.contains("timeout") {
        Some(crate::errors::LIMIT_TIMEOUT)
    } else if err_lower.contains("already in use") || err_lower.contains("eaddrinuse") {
        Some(crate::errors::RESOURCE_BUSY)
    } else if err_lower.contains("out of memory")
        || err_lower.contains("enomem")
        || err_lower.contains("oom")
    {
        Some(crate::errors::LIMIT_OOM)
    } else {
        None
    }
}

/// Special-case dispatcher for `yu agent` that turns a bare
/// invocation (no subcommand) on an interactive TTY into either
/// `setup` (when the agent has not been configured yet) or `chat`
/// (when it has). Falls through to the standard help-table behavior
/// for non-TTY callers — scripts piping `yu agent | jq` still see
/// the machine-readable command list — and for explicit `--help`.
fn dispatch_agent(args: &[String]) -> Result<Option<String>, String> {
    // Explicit help should not be hijacked.
    let explicit_help =
        args.len() >= 2 && matches!(args[1].as_str(), "--help" | "-h" | "help" | "--schema");
    if !explicit_help && args.len() == 1 {
        use std::io::IsTerminal;
        let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
        if interactive {
            let config = crate::config::current_snapshot();
            config.ensure_valid()?;
            let cfg = &config.agent;
            let mut rewritten: Vec<String> = Vec::with_capacity(3);
            rewritten.push(args[0].clone());
            if agent::setup::is_ready(cfg).is_ok() {
                rewritten.push("chat".into());
            } else {
                // Land directly on the LLM wizard rather than the
                // modality picker — `yu agent` not being ready almost
                // always means the conversational LLM isn't configured.
                rewritten.push("setup".into());
                rewritten.push("llm".into());
            }
            return dispatch_builtin(&rewritten, "agent", agent::run);
        }
    }
    dispatch_builtin(args, "agent", agent::run)
}

fn dispatch_builtin(
    args: &[String],
    app_name: &str,
    handler: fn(&str, &[String]) -> Result<Value, String>,
) -> Result<Option<String>, String> {
    // `yu <primitive>` and `yu <primitive> --help|-h|help` render the
    // same machine-readable command list. Doing this here means every
    // primitive picks up help support uniformly.
    let help_only = args.len() == 1
        || (args.len() == 2 && matches!(args[1].as_str(), "--help" | "-h" | "help"));
    if help_only {
        let output = crate::cli_catalog::namespace_help(app_name)
            .ok_or_else(|| format!("no public help catalogue for: yu {app_name}"))?;
        return Ok(Some(output.to_string()));
    }

    // yu <primitive> --schema → show all command schemas for this primitive
    if args.len() == 2 && args[1] == "--schema" {
        return cli_help::show_builtin_schema(app_name);
    }

    let command = &args[1];
    let cmd_args: Vec<String> = args[2..].to_vec();

    // Operands after -- are data, including an object ID named --schema.
    if app_commands::schema_requested(&cmd_args) {
        return cli_help::show_command_schema(app_name, command);
    }

    let needs_config = match app_name {
        "model" => !matches!(command.as_str(), "list" | "catalog" | "unload"),
        "ai" => matches!(command.as_str(), "chat" | "tool"),
        "cloud" => command == "run",
        _ => false,
    };
    if needs_config {
        crate::config::current_snapshot().ensure_valid()?;
    }

    let start = std::time::Instant::now();
    let audit_p = audit_path();

    let result = handler(command, &cmd_args);

    match &result {
        Ok(v) => {
            audit::log_entry(&audit_p, app_name, command, &cmd_args, start, "ok", None);
            // A handler that has already written its human-facing output
            // to stdout (e.g. `yu agent ask` printing the plain-text
            // answer) signals "nothing more to render" by returning
            // `Value::Null`. Without this special case the dispatcher
            // would print a stray `null` line after the answer. No
            // existing CLI command currently returns Value::Null as its
            // top-level result, so this is safe to apply uniformly.
            if v.is_null() {
                Ok(None)
            } else {
                Ok(Some(v.to_string()))
            }
        }
        Err(e) => {
            audit::log_entry(
                &audit_p,
                app_name,
                command,
                &cmd_args,
                start,
                "error",
                Some(e),
            );
            // Same shape as `dispatch_app`: failures stay failures
            // (exit code 1) even when we attach a recovery envelope.
            // main.rs parses Err strings that are JSON objects and
            // surfaces them as-is, so consumers still get the structured
            // recovery payload.
            if let Some(recovery) = recovery_hint(e) {
                let mut err_output = json!({
                    "error": e.to_string(),
                    "recovery": recovery,
                });
                if let Some(code) = error_code_from_hint(e) {
                    err_output["code"] = json!(code);
                }
                Err(err_output.to_string())
            } else {
                Err(e.clone())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/router.rs"));
}
