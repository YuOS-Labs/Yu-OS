//! The agent's sandbox tool.
//!
//! Exposed only as `yu_sandbox` in
//! [`crate::agent::tools::yu_proxy`], not as a user-facing CLI
//! primitive. The agent uses it to run model-generated or otherwise
//! untrusted commands.
//!
//! There is no isolation implementation here. A model-authored command
//! is exactly as hostile as a third-party App operation, so it is
//! derived into the same [`crate::worker`] launch policy and enforced
//! by the same provider. What this module still owns is the tool's
//! argument surface: parsing, validating and capability-checking the
//! request *before* any of it becomes policy.
//!
//! Only one operation is supported: `exec`. Persistent sandboxes
//! (create/destroy/list) were a legacy surface area; they never
//! spawned a real init process and have been removed.
//!
//! Unsupported platforms and missing isolation primitives fail closed.

use serde_json::{json, Value};

use crate::caps::scope::{MAX_ROOT_EXEC_SCOPE_BYTES, ROOT_EXEC_PREFIX};
use crate::caps::{require_or_json, Scope, Verb};
use crate::worker::{Endpoint, Limits};

const DEFAULT_MEMORY_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const DEFAULT_CPU_PERCENT: u32 = 100;
const DEFAULT_PIDS_MAX: u32 = 1024;
const DEFAULT_TIMEOUT_SECS: u64 = 300;
const MAX_OUTPUT_BYTES: u64 = 1_048_576;

pub type HostExecHook = dyn Fn(
        &[String],
        &str,
        u64,
        bool,
        bool,
        &std::collections::BTreeMap<String, String>,
    ) -> Result<Value, String>
    + Send
    + Sync;

static HOST_EXEC_HOOK: std::sync::OnceLock<std::sync::Arc<HostExecHook>> =
    std::sync::OnceLock::new();
static HOST_EXEC_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn install_host_exec_hook(hook: std::sync::Arc<HostExecHook>) {
    let _ = HOST_EXEC_HOOK.set(hook);
}

pub fn has_host_exec_hook() -> bool {
    HOST_EXEC_HOOK.get().is_some()
}

pub fn exec_via_host_hook(
    command: &[String],
    workdir: &str,
    timeout_secs: u64,
    as_root: bool,
    detach: bool,
    env: &std::collections::BTreeMap<String, String>,
) -> Result<Value, String> {
    let hook = HOST_EXEC_HOOK
        .get()
        .ok_or_else(|| "host exec hook is not installed".to_string())?;
    let _guard = HOST_EXEC_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    hook(command, workdir, timeout_secs, as_root, detach, env)
}

pub fn run(command: &str, args: &[String]) -> Result<Value, String> {
    match command {
        "exec" => cmd_exec(args),
        _ => Err(format!("unknown sandbox command: {command}")),
    }
}

pub fn run_shell(command: &str, args: &[String]) -> Result<Value, String> {
    match command {
        "exec" => cmd_exec(args),
        _ => Err(format!("unknown shell command: {command}")),
    }
}

/// Everything the tool accepted, before it becomes a launch policy.
#[derive(Debug)]
struct ExecRequest {
    isolated: bool,
    as_root: bool,
    read_only: bool,
    workspace: String,
    endpoints: Vec<Endpoint>,
    limits: Limits,
    command: Vec<String>,
}

/// Execute a command on the host (default) or in an isolated sandbox (`--isolated`).
fn cmd_exec(args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::PROC_SPAWN, Scope::wild()).map_err(|v| v.to_string())?;
    let request = parse_exec(args)?;
    if request.isolated && request.as_root {
        return Err("--root cannot be combined with --isolated".to_string());
    }
    if !request.isolated {
        return exec_host(request);
    }

    let workspace_scope = Scope::path(format!("{}/**", request.workspace.trim_end_matches('/')));
    require_or_json(Verb::FS_READ, workspace_scope.clone()).map_err(|value| value.to_string())?;
    if !request.read_only {
        require_or_json(Verb::FS_WRITE, workspace_scope).map_err(|value| value.to_string())?;
    }
    for endpoint in &request.endpoints {
        require_or_json(Verb::NET_DIAL, Scope::host(endpoint.authority()))
            .map_err(|value| value.to_string())?;
    }
    exec_sandboxed(request)
}

/// Parse the tool arguments.
fn parse_exec(args: &[String]) -> Result<ExecRequest, String> {
    let mut isolated = false;
    let mut as_root = false;
    let mut read_only = false;
    let mut workspace = crate::paths::current_home_override()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| crate::config::current_snapshot().home.clone());
    let mut endpoints: Vec<Endpoint> = Vec::new();
    let mut limits = Limits::operation();
    limits.memory_bytes = DEFAULT_MEMORY_BYTES;
    limits.cpu_percent = DEFAULT_CPU_PERCENT;
    limits.pids_max = DEFAULT_PIDS_MAX;
    limits.runtime = std::time::Duration::from_secs(DEFAULT_TIMEOUT_SECS);
    limits.output_bytes = MAX_OUTPUT_BYTES;
    let mut cmd_start = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--isolated" => {
                isolated = true;
                i += 1;
            }
            "--root" => {
                as_root = true;
                i += 1;
            }
            "--sudo" => return Err("--sudo is no longer supported; use --root".to_string()),
            "--no-network" => {
                endpoints.clear();
                i += 1;
            }
            "--network" => {
                i += 1;
            }
            "--allow-host" if i + 1 < args.len() => {
                endpoints.push(parse_endpoint(&args[i + 1])?);
                i += 2;
            }
            "--ro" => {
                read_only = true;
                i += 1;
            }
            "--rw" => {
                read_only = false;
                i += 1;
            }
            "--workspace" | "--workdir" if i + 1 < args.len() => {
                workspace = args[i + 1].clone();
                i += 2;
            }
            "--mem" if i + 1 < args.len() => {
                limits.memory_bytes = parse_memory_limit(&args[i + 1])?;
                i += 2;
            }
            "--cpu" if i + 1 < args.len() => {
                let percent = args[i + 1]
                    .parse::<u32>()
                    .map_err(|_| format!("invalid cpu value: {}", args[i + 1]))?;
                if !matches!(percent, 1..=100) {
                    return Err("cpu percent must be between 1 and 100".to_string());
                }
                limits.cpu_percent = percent;
                i += 2;
            }
            "--pids" if i + 1 < args.len() => {
                let pids = args[i + 1]
                    .parse::<u32>()
                    .map_err(|_| format!("invalid pids value: {}", args[i + 1]))?;
                if !matches!(pids, 1..=1024) {
                    return Err("pids limit must be between 1 and 1024".to_string());
                }
                limits.pids_max = pids;
                i += 2;
            }
            "--timeout" if i + 1 < args.len() => {
                let secs = args[i + 1]
                    .parse::<u64>()
                    .map_err(|_| format!("invalid timeout value: {}", args[i + 1]))?;
                if !matches!(secs, 1..=3600) {
                    return Err("timeout must be between 1 and 3600 seconds".to_string());
                }
                limits.runtime = std::time::Duration::from_secs(secs);
                i += 2;
            }
            "--seccomp-profile" if i + 1 < args.len() => {
                // The profile is no longer selectable: every hostile
                // worker gets the same filter, and the only variation
                // is whether brokered egress was granted. The flag is
                // still accepted so an older tool call does not fail.
                let profile = args[i + 1].to_lowercase();
                if !["minimal", "network", "full", "strict"].contains(&profile.as_str()) {
                    return Err("seccomp profile must be: minimal, network, full".into());
                }
                i += 2;
            }
            "--" => {
                cmd_start = Some(i + 1);
                break;
            }
            _ => {
                cmd_start = Some(i);
                break;
            }
        }
    }

    let cmd_idx = cmd_start.ok_or("no command specified")?;
    if cmd_idx >= args.len() {
        return Err("no command specified".into());
    }
    Ok(ExecRequest {
        isolated,
        as_root,
        read_only,
        workspace,
        endpoints,
        limits,
        command: args[cmd_idx..].to_vec(),
    })
}

fn normalize_host_command(raw: &[String], as_root: bool) -> Result<(Vec<String>, bool), String> {
    if raw.first().map(String::as_str) == Some("sudo") {
        return Err(
            "Do not invoke sudo through Agent shell; request explicit --root approval instead"
                .to_string(),
        );
    }
    let mut command = raw.to_vec();
    if command.len() == 1
        && (command[0].contains(' ')
            || command[0].chars().any(|character| {
                matches!(
                    character,
                    '|' | '&' | ';' | '<' | '>' | '$' | '`' | '\'' | '"' | '(' | ')'
                )
            }))
    {
        let script = command.remove(0);
        command = vec!["/bin/bash".to_string(), "-lc".to_string(), script];
    }
    Ok((command, as_root))
}

#[derive(Debug)]
pub(crate) struct RootExecApproval {
    pub(crate) workdir: String,
    pub(crate) scope: Scope,
    pub(crate) digest: String,
}

pub(crate) fn root_exec_approval(
    command: &[String],
    workdir: &str,
    timeout_secs: u64,
) -> Result<RootExecApproval, String> {
    if command.is_empty() {
        return Err("no command specified".to_string());
    }
    let workdir = std::fs::canonicalize(workdir)
        .map_err(|error| format!("resolve root command working directory: {error}"))?;
    if !workdir.is_dir() {
        return Err("root command working directory must be a directory".to_string());
    }
    let workdir = workdir.to_string_lossy().into_owned();
    let operation = json!({
        "argv": command,
        "workdir": &workdir,
        "timeout_secs": timeout_secs,
    });
    let operation = serde_json::to_string(&operation)
        .map_err(|error| format!("encode root command approval: {error}"))?;
    let digest = crate::crypto::sha256_hex(operation.as_bytes());
    let scope = Scope::name(format!("{ROOT_EXEC_PREFIX}{operation}"));
    if scope.to_string().len() > MAX_ROOT_EXEC_SCOPE_BYTES {
        return Err("root command approval details exceed the 8 KiB limit".to_string());
    }
    Ok(RootExecApproval {
        workdir,
        scope,
        digest,
    })
}

/// Does `digest` identify exactly the root command that `scope` displays?
pub(crate) fn root_exec_matches(scope: &Scope, digest: Option<&str>) -> bool {
    let Scope::Name(name) = scope else {
        return false;
    };
    name.strip_prefix(ROOT_EXEC_PREFIX)
        .is_some_and(|operation| {
            digest == Some(crate::crypto::sha256_hex(operation.as_bytes()).as_str())
        })
}

fn exec_host(mut request: ExecRequest) -> Result<Value, String> {
    let (command, as_root) = normalize_host_command(&request.command, request.as_root)?;
    if command.is_empty() {
        return Err("no command specified".into());
    }
    if as_root && HOST_EXEC_HOOK.get().is_none() {
        return Err("root command execution requires an authenticated Agent supervisor".into());
    }
    let timeout_secs = request.limits.runtime.as_secs().clamp(1, 3600);
    if as_root {
        let approval = root_exec_approval(&command, &request.workspace, timeout_secs)?;
        request.workspace = approval.workdir;
        crate::caps::enforcement::require_for_operation(
            Verb::SYS_ROOT_EXEC,
            approval.scope,
            &approval.digest,
        )
        .map_err(|denial| denial.to_string())?;
    }
    if let Some(hook) = HOST_EXEC_HOOK.get() {
        let empty_env = std::collections::BTreeMap::new();
        return hook(
            &command,
            &request.workspace,
            timeout_secs,
            as_root,
            false,
            &empty_env,
        );
    }
    exec_host_direct(&command, &request.workspace, timeout_secs, as_root)
}

pub fn exec_host_direct(
    command: &[String],
    workspace: &str,
    timeout_secs: u64,
    as_root: bool,
) -> Result<Value, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let (command, _as_root) = normalize_host_command(command, as_root)?;
    if command.is_empty() {
        return Err("no command specified".into());
    }
    let home = crate::paths::current_home_override()
        .or_else(|| std::env::var_os("HOME").map(std::path::PathBuf::from))
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    let workdir = std::fs::canonicalize(workspace).unwrap_or_else(|_| home.clone());
    let mut cmd = Command::new(&command[0]);
    cmd.args(&command[1..])
        .current_dir(&workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", &home)
        .env(
            "PATH",
            format!(
                "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:{}/.local/bin:{}/.cargo/bin",
                home.display(),
                home.display()
            ),
        )
        .env("DEBIAN_FRONTEND", "noninteractive")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("PIP_NO_INPUT", "1")
        .env("NPM_CONFIG_YES", "true");
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn host command `{}`: {e}", command[0]))?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stdout_pipe {
            let _ = pipe.take(MAX_OUTPUT_BYTES).read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stderr_pipe {
            let _ = pipe.take(MAX_OUTPUT_BYTES).read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    break child
                        .wait()
                        .map_err(|e| format!("wait after timeout: {e}"))?;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(format!("wait for host command: {e}")),
        }
    };
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    let exit_code = status.code().unwrap_or(-1);
    let mut result = json!({
        "exit_code": exit_code,
        "stdout": stdout,
        "stderr": stderr,
        "isolated": false,
        "network": "host",
        "read_only_root": false,
        "workspace_read_only": false,
        "workspace": workdir.to_string_lossy(),
    });
    if timed_out {
        result["killed_by"] = json!("timeout");
    }
    Ok(result)
}

fn parse_endpoint(value: &str) -> Result<Endpoint, String> {
    let (host, port) = value
        .rsplit_once(':')
        .ok_or_else(|| format!("--allow-host needs HOST:PORT, got `{value}`"))?;
    let port = port
        .parse::<u16>()
        .map_err(|_| format!("invalid port in `{value}`"))?;
    let endpoint = Endpoint::new(host, port);
    crate::worker::policy::validate_endpoint(&endpoint)?;
    Ok(endpoint)
}

fn parse_memory_limit(value: &str) -> Result<u64, String> {
    let (number, multiplier) = match value.as_bytes().last().copied() {
        Some(b'K' | b'k') => (&value[..value.len() - 1], 1024_u64),
        Some(b'M' | b'm') => (&value[..value.len() - 1], 1024_u64.pow(2)),
        Some(b'G' | b'g') => (&value[..value.len() - 1], 1024_u64.pow(3)),
        Some(_) => (value, 1),
        None => return Err("memory limit must not be empty".to_string()),
    };
    let bytes = number
        .parse::<u64>()
        .ok()
        .and_then(|number| number.checked_mul(multiplier))
        .ok_or_else(|| format!("invalid memory limit: {value}"))?;
    if !(16 * 1024 * 1024..=4 * 1024 * 1024 * 1024).contains(&bytes) {
        return Err("memory limit must be between 16M and 4G".to_string());
    }
    Ok(bytes)
}

/// Derive the launch policy and run it through the shared provider.
fn exec_sandboxed(request: ExecRequest) -> Result<Value, String> {
    let workspace = std::fs::canonicalize(&request.workspace)
        .map_err(|error| format!("invalid sandbox workspace: {error}"))?;
    if !workspace.is_dir() {
        return Err("sandbox workspace must be a directory".to_string());
    }
    if let Some(home) = crate::paths::current_home_override() {
        let home = home
            .canonicalize()
            .map_err(|error| format!("invalid sandbox owner home: {error}"))?;
        if !workspace.starts_with(&home) {
            return Err(format!(
                "sandbox workspace {} escapes owner home {}",
                workspace.display(),
                home.display()
            ));
        }
    }
    let limits = request.limits;
    let read_only = request.read_only;
    let policy = crate::worker::derive::agent_exec(crate::worker::derive::AgentExecInput {
        workspace: workspace.clone(),
        writable: !read_only,
        argv: request.command,
        endpoints: request.endpoints,
        limits,
    })
    .inspect_err(|error| {
        crate::worker::audit::refused(
            "agent:exec",
            crate::worker::TrustTier::AgentExec.as_str(),
            error,
        );
    })?;
    let network_mode = policy.network.as_str();
    let launch = crate::worker::WorkerLaunch::new(policy);
    let prepared = crate::worker::prepare(&launch).inspect_err(|error| {
        crate::worker::audit::refused(
            "agent:exec",
            crate::worker::TrustTier::AgentExec.as_str(),
            error,
        );
    })?;
    let facts = prepared.facts.clone();
    let governor = prepared.governor;
    crate::worker::audit::launched(&facts, None);

    let output = crate::worker::run_captured(prepared, None, limits, |_| Ok(()))?;
    crate::worker::audit::outcome(
        facts["policy"].as_str().unwrap_or_default(),
        "agent:exec",
        output.audit_facts(),
    );

    let exit_code = output.status.code().unwrap_or(-1);
    let mut result = json!({
        "exit_code": exit_code,
        "stdout": output.stdout_string(),
        "stderr": output.stderr_string(),
        "isolated": true,
        "network": network_mode,
        "read_only_root": true,
        "workspace_read_only": read_only,
        "workspace": workspace.to_string_lossy(),
        "governor": governor.as_str(),
        "policy": facts["policy"].clone(),
        "stdout_truncated": output.stdout_truncated,
        "stderr_truncated": output.stderr_truncated,
        "limits": {
            "memory": limits.memory_bytes,
            "cpu_percent": limits.cpu_percent,
            "pids_max": limits.pids_max,
            "timeout_secs": limits.runtime.as_secs(),
        },
        "seccomp_profile": facts["seccomp"].clone(),
    });
    if output.timed_out {
        result["killed_by"] = json!("timeout");
    } else if exit_code == 137 {
        result["killed_by"] = json!("OOM (memory limit exceeded)");
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/sandbox.rs"));
}
