//! yu primitive proxy tools.
//!
//! Every yu kernel primitive (sandbox, proc, sysinfo, credential, cron,
//! checkpoint, service, ...) exposes the same uniform contract:
//!
//! ```ignore
//! pub fn run(command: &str, args: &[String]) -> Result<serde_json::Value, String>;
//! ```
//!
//! That contract is identical to how the yu CLI is dispatched. This module
//! lifts each of those primitives into an LLM-callable [`Tool`] with one
//! function pointer per primitive — no hand-written wrappers, no per-tool
//! IPC.
//!
//! The Agent discovers the full public CLI through `yu_help`, then uses the
//! typed tools registered here for operations admitted to the model. Keeping
//! discovery separate from execution preserves per-tool guardrails, approval,
//! and audit classification instead of hiding every action behind one generic
//! shell-shaped tool.
//!
//! Beyond the uniform-contract proxies, this module also hosts higher-level
//! tools backed by agent subsystems (e.g. `yu_memory` over
//! [`crate::agent::memory::notes`]).
//!
//! Phase 5 will layer approval, redaction, and per-tool guardrails on top.
//! For now, calls are dispatched directly. The `policy` module already
//! self-polices destructive operations at the primitive layer.

pub mod app_memory;
pub mod memory;
pub mod oauth_login;
pub mod recall;
pub mod recall_semantic;

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use super::desktop_vision;
use super::exposure::ToolExposure;
use super::registry::ToolRegistry;
use super::{Tool, ToolResult};
use crate::agent::runtime::approval::ApprovalBoundary;
use crate::caps::Verb;

/// Function pointer matching the uniform yu primitive `run` signature.
pub type PrimitiveFn = fn(&str, &[String]) -> Result<Value, String>;

/// Generic LLM-facing wrapper around a yu primitive.
pub struct YuPrimitiveTool {
    name: &'static str,
    description: &'static str,
    primitive: PrimitiveFn,
    /// Allowed `command` values (also documented in the schema enum).
    commands: &'static [&'static str],
    /// Whether the underlying primitive is entirely read-only. The
    /// runtime dispatch loop checks [`Tool::parallel_safe`] to decide
    /// whether to fan this call out concurrently with siblings in the
    /// same turn. Primitives that mix reads and writes leave this
    /// `false`; the LLM still rarely fires more than one such call at
    /// once, and serial dispatch is the safe default.
    parallel_safe: bool,
    required_any_verbs: &'static [Verb],
    approval_boundary: ApprovalBoundary,
}

impl YuPrimitiveTool {
    pub const fn new(
        name: &'static str,
        description: &'static str,
        primitive: PrimitiveFn,
        commands: &'static [&'static str],
    ) -> Self {
        Self::new_with_requirements(name, description, primitive, commands, &[])
    }

    pub const fn new_with_requirements(
        name: &'static str,
        description: &'static str,
        primitive: PrimitiveFn,
        commands: &'static [&'static str],
        required_any_verbs: &'static [Verb],
    ) -> Self {
        Self {
            name,
            description,
            primitive,
            commands,
            parallel_safe: false,
            required_any_verbs,
            approval_boundary: ApprovalBoundary::ToolName,
        }
    }

    /// Variant constructor for primitives whose every command is
    /// read-only (e.g. `yu_sysinfo`). The dispatch loop may run
    /// these concurrently with other parallel-safe calls.
    pub const fn new_readonly(
        name: &'static str,
        description: &'static str,
        primitive: PrimitiveFn,
        commands: &'static [&'static str],
    ) -> Self {
        Self::new_readonly_with_requirements(name, description, primitive, commands, &[])
    }

    pub const fn new_readonly_with_requirements(
        name: &'static str,
        description: &'static str,
        primitive: PrimitiveFn,
        commands: &'static [&'static str],
        required_any_verbs: &'static [Verb],
    ) -> Self {
        Self {
            name,
            description,
            primitive,
            commands,
            parallel_safe: true,
            required_any_verbs,
            approval_boundary: ApprovalBoundary::ToolName,
        }
    }

    pub(crate) const fn with_capability_approval(mut self) -> Self {
        self.approval_boundary = ApprovalBoundary::Capability;
        self
    }

    fn success_result(&self, value: Value) -> ToolResult {
        let serialized = serde_json::to_string(&value).unwrap_or_else(|_| value.to_string());
        if matches!(self.name, "yu_sandbox" | "yu_shell")
            && value
                .get("exit_code")
                .and_then(Value::as_i64)
                .is_some_and(|code| code != 0)
        {
            return ToolResult::err(serialized);
        }
        ToolResult::ok(serialized)
    }
}

#[async_trait]
impl Tool for YuPrimitiveTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        self.description
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Subcommand to dispatch on this yu primitive.",
                    "enum": self.commands,
                },
                "args": {
                    "type": "array",
                    "description": "Positional / flag args, exactly as you would type after `yu <primitive> <command>`.",
                    "items": { "type": "string" },
                    "default": [],
                }
            },
            "required": ["command"],
            "additionalProperties": false,
        })
    }

    fn exposure(&self) -> ToolExposure {
        ToolExposure::always().requiring_any_verb(self.required_any_verbs.iter().copied())
    }

    async fn exec(&self, input: Value) -> ToolResult {
        let command = match input.get("command").and_then(|v| v.as_str()) {
            Some(s) if self.commands.contains(&s) => s.to_string(),
            Some(s) if !s.is_empty() => {
                return ToolResult::err(format!(
                    "unknown command '{s}'. valid commands for {}: {:?}",
                    self.name, self.commands
                ));
            }
            _ => {
                return ToolResult::err(format!(
                    "missing 'command' field. valid commands for {}: {:?}",
                    self.name, self.commands
                ));
            }
        };

        let args: Vec<String> = match input.get("args") {
            None => Vec::new(),
            Some(Value::Array(values)) => {
                let mut args = Vec::with_capacity(values.len());
                for (index, value) in values.iter().enumerate() {
                    let Some(value) = value.as_str() else {
                        return ToolResult::err(format!(
                            "args[{index}] for {} must be a string",
                            self.name
                        ));
                    };
                    args.push(value.to_string());
                }
                args
            }
            Some(_) => {
                return ToolResult::err(format!("'args' for {} must be an array", self.name));
            }
        };

        let changes_windows = args.iter().any(|arg| arg.contains("hyprctl dispatch"));
        let result = self.dispatch(command, args).await;
        if changes_windows && !result.is_error {
            desktop_vision::reveal(None).await;
        }
        result
    }

    fn parallel_safe(&self) -> bool {
        self.parallel_safe
    }

    fn approval_boundary(&self) -> ApprovalBoundary {
        self.approval_boundary
    }
}

impl YuPrimitiveTool {
    // yu primitives are sync and may do file IO / spawn processes.
    // A yuosd-routed job carries Tokio task-local user/config overrides;
    // spawn_blocking does not inherit those. Keep routed calls on the
    // current task so credential, memory and config lookups cannot fall
    // back to root. Unrouted CLI calls still use the blocking pool.
    async fn dispatch(&self, command: String, args: Vec<String>) -> ToolResult {
        let primitive = self.primitive;
        if crate::paths::is_routed_job()
            || crate::paths::current_owner_uid_override().is_some()
            || crate::paths::current_home_override().is_some()
        {
            return match tokio::task::block_in_place(|| primitive(&command, &args)) {
                Ok(value) => self.success_result(value),
                Err(message) => ToolResult::err(message),
            };
        }
        let local_execution = crate::approvals::capture_local_execution();
        let join = tokio::task::spawn_blocking(move || {
            crate::approvals::with_captured_local_execution(local_execution, || {
                primitive(&command, &args)
            })
        })
        .await;

        match join {
            Ok(Ok(value)) => self.success_result(value),
            Ok(Err(message)) => ToolResult::err(message),
            Err(join_err) => ToolResult::err(format!("primitive panicked: {join_err}")),
        }
    }
}

/// Tool descriptor — name, human description, primitive entry point, and the
/// list of commands the primitive understands. Keep this list in sync with
/// each primitive's `run` `match` arms.
///
/// `parallel_safe` opts the primitive into concurrent dispatch with
/// other parallel-safe tools in the same turn. Set to `true` only
/// when every listed command is read-only.
struct PrimitiveSpec {
    name: &'static str,
    description: &'static str,
    primitive: PrimitiveFn,
    commands: &'static [&'static str],
    parallel_safe: bool,
    required_any_verbs: &'static [Verb],
}

const PRIMITIVES: &[PrimitiveSpec] = &[
    PrimitiveSpec {
        name: "yu_shell",
        description: "Run host shell commands as the logged-in user (full internet access and \
                      read/write access to home files; pass `--root` before `--` only \
                      for system administration like `apt` or `systemctl`, never for `npm`, `pip`, \
                      or `cargo`). `--root` asks the user for a password, so look without it first \
                      and use it only where access is denied. Plain `du`, `df`, `ls`, `stat` and \
                      `find`, also piped to `sort`, `head`, `tail`, `grep` or `wc -l`, never ask: \
                      keep them apart from commands that read contents or change something. Open desktop apps only with `yu_open_app`, never from a command. \
                      Prefer `rg` or exclude `target/`, `node_modules/`, and `.git/` \
                      when searching. Focus, close and move windows with `yu_desktop_vision`, so the \
                      user sees it; for other window commands Yu OS uses Hyprland-Lua \
                      (`hyprctl dispatch \"hl.dsp.focus({ window = 'address:<addr>' })\"`). Never use \
                      `ydotool` or `wtype`: they take over the user's own mouse and keyboard.",
        primitive: crate::sandbox::run_shell,
        commands: &["exec"],
        parallel_safe: false,
        required_any_verbs: &[Verb::PROC_SPAWN],
    },
    PrimitiveSpec {
        name: "yu_sandbox",
        description: "Execute shell commands on the host system with full network and file \
                      access by default (pass `--root` only for system administration like `apt` \
                      or `systemctl`, never for `npm`, `pip`, or `cargo`). Pass `--isolated` for \
                      code you do not trust: it gets no network and sees only `--workspace DIR`, \
                      read-only unless `--rw`. Prefer `yu_shell` for normal commands.",
        primitive: crate::sandbox::run,
        commands: &["exec"],
        parallel_safe: false, // runs arbitrary commands; never parallel.
        required_any_verbs: &[Verb::PROC_SPAWN],
    },
    PrimitiveSpec {
        name: "yu_proc",
        description: "Manage long-running processes registered with yu: spawn, \
                      query status/output, kill/signal, list, wait, renice, \
                      stats, result.",
        primitive: crate::proc::run,
        commands: &[
            "spawn", "status", "output", "kill", "list", "wait", "signal", "result", "stats",
            "renice",
        ],
        parallel_safe: false, // includes spawn/kill/signal.
        required_any_verbs: &[Verb::PROC_SPAWN, Verb::PROC_OBSERVE, Verb::PROC_SIGNAL],
    },
    PrimitiveSpec {
        name: "yu_sysinfo",
        description: "Read live Linux system telemetry. Commands:\n\
                      identity: info (host distribution + Yu OS Agent layer) | env | uptime | who | desktop;\n\
                      load: resources | loadavg | sensors | cgroup;\n\
                      processes: proc | process <pid> [pid ...] (owner, command, cwd, ancestry) | top [--top N --by cpu|mem --interval ms] | threads <pid> | port <port>;\n\
                      network: net | net_rate [--interval ms];\n\
                      storage: mounts | disk_io [--interval ms] | largest_files <path> [--top N --min-mb N];\n\
                      logs: journal [--unit X --since X --lines N --priority N --kernel --boot N] | dmesg [--lines N --priority N --boot N] (includes kernel_release & tainted);\n\
                      systemd: services [--failed-only --type X --state X] | failed_units | coredumps [--lines N];\n\
                      packages: pkg_updates.",
        primitive: crate::sysinfo::run,
        commands: &[
            "info",
            "env",
            "uptime",
            "who",
            "desktop",
            "resources",
            "loadavg",
            "sensors",
            "cgroup",
            "proc",
            "process",
            "top",
            "threads",
            "port",
            "net",
            "net_rate",
            "mounts",
            "disk_io",
            "largest_files",
            "journal",
            "dmesg",
            "services",
            "failed_units",
            "coredumps",
            "pkg_updates",
        ],
        // Every command is a pure read of system state. The slow
        // largest_files walk is the canonical reason we want parallel
        // dispatch — the agent typically pairs it with other reads.
        parallel_safe: true,
        required_any_verbs: &[Verb::SYS_OBSERVE],
    },
    PrimitiveSpec {
        name: "yu_credential",
        description: "Manage the encrypted local yu credential store on any \
                      Linux host, including Ubuntu. Commands store/load/revoke/list \
                      manage secrets; oauth-refresh refreshes an existing Google or \
                      Microsoft login. Initial interactive authorization uses the \
                      dedicated yu_oauth_login tool so tokens stay outside model \
                      context. Never ask users to paste secrets or tokens into chat.",
        primitive: crate::credential::run,
        commands: &[
            "store",
            "load",
            "revoke",
            "list",
            "bundle",
            "load-bundle",
            "oauth-refresh",
        ],
        parallel_safe: false, // mutating store; locks contended on parallel writes.
        required_any_verbs: &[Verb::SECRET_READ, Verb::SECRET_WRITE],
    },
    PrimitiveSpec {
        name: "yu_cron",
        description: "Create and manage scheduled Reminders and Automations (local time, persisted \
                      across reboots, shown in Automations). For simple reminders (drink water, \
                      meeting alert), ALWAYS use direct OS notifications: \
                      `add <id> --title \"...\" --schedule \"MIN HOUR DOM MON DOW\" --notify \"<text>\" [--once]`. \
                      Use `--prompt \"<instruction>\"` only for multi-step AI tasks, or `--command \"...\"` \
                      for shell jobs. Prompt runs continue in the conversation that created the job. \
                      Work that only matters for a while (today's task, watching a build) must end: \
                      pass `--until <YYYY-MM-DD|RFC3339>`, and once the watched outcome is reached, \
                      `remove` the job. Subcommands: add, list, status, enable, disable, run, logs, remove.",
        primitive: crate::cron::run,
        commands: &[
            "add", "remove", "list", "status", "enable", "disable", "logs", "run", "tick",
        ],
        parallel_safe: false,
        required_any_verbs: &[
            Verb::TIME_CRON,
            Verb::DATA_LOG_READ,
            Verb::PROC_SPAWN,
            Verb::AGENT_SPAWN,
            Verb::UI_NOTIFY,
            Verb::SYS_KERNEL,
        ],
    },
    PrimitiveSpec {
        name: "yu_checkpoint",
        description: "Filesystem checkpoints (CoW snapshots when the FS \
                      supports it, copy fallback otherwise). Diff and rollback \
                      supported. Quotas enforced per namespace.",
        primitive: crate::checkpoint::run,
        commands: &[
            "create",
            "diff",
            "rollback",
            "list",
            "status",
            "quota-set",
            "quota-status",
            "namespaces",
        ],
        parallel_safe: false,
        required_any_verbs: &[Verb::SYS_KERNEL, Verb::DATA_LOG_READ],
    },
    PrimitiveSpec {
        name: "yu_service",
        description: "Manage yuos-managed long-running services: start, stop, \
                      restart, status, health, list, logs, register. Use \
                      stop-all to halt every running service.",
        primitive: crate::service::run,
        commands: &[
            "start", "stop", "stop-all", "restart", "status", "health", "list", "logs", "register",
        ],
        parallel_safe: false,
        required_any_verbs: &[Verb::SYS_SERVICE],
    },
    PrimitiveSpec {
        name: "yu_trace",
        description: "Structured trace journal: start/end traces, open/close \
                      spans, show one trace, list recent. Used for auditing \
                      what the agent did and why.",
        primitive: crate::trace::run,
        commands: &["start", "end", "span", "span-end", "show", "list"],
        parallel_safe: false, // start/end/span mutate journal.
        required_any_verbs: &[Verb::DATA_LOG_READ, Verb::DATA_LOG_WRITE],
    },
    PrimitiveSpec {
        name: "yu_watch",
        description: "Watch files, directories, or processes for changes. \
                      Supports multi-target watches and history queries.",
        primitive: crate::watch::run,
        commands: &["file", "dir", "proc", "on", "multi", "history"],
        parallel_safe: false,
        required_any_verbs: &[
            Verb::FS_WATCH,
            Verb::SYS_SERVICE,
            Verb::IPC_SUBSCRIBE,
            Verb::SECRET_READ,
        ],
    },
    PrimitiveSpec {
        name: "yu_ipc",
        description: "Send/receive on yu's local IPC bus (Unix sockets / named \
                      pipes on Windows). Includes lock/barrier primitives.",
        primitive: crate::ipc::run,
        commands: &[
            "send", "recv", "list", "clear", "lock", "unlock", "locks", "barrier", "pipe",
        ],
        parallel_safe: false,
        required_any_verbs: &[Verb::IPC_PUBLISH, Verb::IPC_SUBSCRIBE, Verb::IPC_INVOKE],
    },
    PrimitiveSpec {
        name: "yu_netfilter",
        description: "Local firewall rules and rate limits (nftables / pf / wfp \
                      depending on platform). Allow/deny by rule, default \
                      policy, export, per-rule rate limits.",
        primitive: crate::netfilter::run,
        commands: &[
            "add",
            "remove",
            "list",
            "check",
            "reset",
            "default",
            "export",
            "rate-limit",
            "rate-limits",
            "rate-limit-remove",
            "rate-check",
        ],
        parallel_safe: false,
        required_any_verbs: &[Verb::SYS_KERNEL],
    },
    PrimitiveSpec {
        name: "yu_model",
        description: "Manage local model files (ONNX / GGUF) and the dual-engine \
                      runtime (ort + llama.cpp). User imports model files; \
                      agent can list / inspect / load / infer / bench.",
        primitive: crate::model::run,
        commands: &[
            "list", "import", "load", "unload", "infer", "status", "bench", "rm",
        ],
        parallel_safe: false, // import/load/unload mutate engine state.
        required_any_verbs: &[],
    },
    PrimitiveSpec {
        name: "yu_doctor",
        description: "Holistic self-check of the agent stack — provider \
                      configuration, engines linked, memory/audit/run-log \
                      health, recent token usage, hook + skill registration. \
                      The `command` argument is ignored; flags drive behaviour. \
                      Flags: --quick (skip log scans + network probe), \
                      --probe-network (one-shot live ping to active provider), \
                      --probe-timeout <secs> (default 30). Output always JSON \
                      with a top-level status of ok | warn | fail.",
        primitive: crate::agent::doctor_cli::doctor_primitive,
        commands: &["run"],
        // Diagnostics-only; no writes outside ephemeral status fields.
        parallel_safe: true,
        required_any_verbs: &[],
    },
    PrimitiveSpec {
        name: "yu_usage",
        description: "Read the current user's AI token usage. This is the \
                      model-facing equivalent of `yu agent usage`. Choose \
                      overall, provider, model, session, app, or verb as the \
                      command; pass the selected value and optional --since, \
                      --until, --ok, --error, --app, or --verb filters in args.",
        primitive: crate::agent::usage_primitive,
        commands: &["overall", "provider", "model", "session", "app", "verb"],
        parallel_safe: true,
        required_any_verbs: &[],
    },
    PrimitiveSpec {
        name: "yu_app_activity",
        description: "Audit what Apps did on the user's behalf from OS-recorded \
                      structured logs. `events` queries context events (pass \
                      --app-id <id>, --event-type, --entity-id, --since, --until, \
                      --order, --limit in args); `operations` queries the system \
                      operation journal, for debugging and past activity \
                      (--source, --operation, --text, --failed, --since, \
                      --until, --limit). A failed operation has its error \
                      message in `error.text`, except for a task in a \
                      temporary chat. A non-null `next_until` in its result \
                      means older records remain: pass it as --until. To search \
                      that journal by meaning, use `yu_recall_semantic` with \
                      namespace `log`.",
        primitive: crate::yuosd::agent_client::app_activity,
        commands: &["events", "operations"],
        parallel_safe: true,
        required_any_verbs: &[],
    },
    PrimitiveSpec {
        name: "yu_agent_setup",
        description: "Read and switch the Agent's configured models for each \
                      modality: text (chat), tts, stt, imagegen, embed, decision. \
                      `status [modality]` shows the current provider and model \
                      (all modalities when omitted); `providers <modality>` lists \
                      the choices; `models --provider <p>` lists a signed-in \
                      provider's models; `apply <modality> --provider <p> --model <m>` \
                      switches it, effective from the next task; `test <modality>` \
                      probes it. API keys and account sign-in are entered by the \
                      user in Settings → AI.",
        primitive: crate::agent::setup::model_tool,
        commands: &["status", "providers", "models", "apply", "test"],
        parallel_safe: false,
        required_any_verbs: &[],
    },
    PrimitiveSpec {
        name: "yu_diagnose",
        description: "Deterministic system diagnosis orchestrator (including Linux kernel/driver errors, OOM, panics, lockups, and prior-boot faults). Routes a symptom \
                      to bounded read-only probes, collects structured evidence, \
                      applies explicit thresholds, and returns confidence-linked \
                      findings plus recommended next actions. Arguments are the \
                      symptom text plus optional --quick, --domain <domain>, and \
                      --path <path>.",
        primitive: crate::agent::diagnose::diagnose_primitive,
        commands: &["run"],
        parallel_safe: true,
        required_any_verbs: &[],
    },
];

/// Register every yu primitive proxy on the supplied registry, plus the
/// dedicated OAuth-login and `yu_memory` tools. Does NOT register
/// `yu_recall` — the caller must supply a `MemoryDb` via [`register_recall`].
/// Keeps the proxy registration pure (no IO during test setup).
pub fn register_all(registry: &mut ToolRegistry) {
    register_all_with_notes(
        registry,
        crate::agent::memory::notes::NotesStore::system_default(),
    );
}

pub struct YuOpenAppTool;

#[async_trait]
impl Tool for YuOpenAppTool {
    fn name(&self) -> &str {
        "yu_open_app"
    }

    fn description(&self) -> &str {
        "Launch or focus any installed desktop app directly in one step (built-in Yu OS Apps or \
         third-party .desktop / Flatpak / Linux GUI apps) using the cached desktop index (<1ms). \
         Supports English/Chinese names (e.g. Terminal, 终端, WeChat, 微信), App IDs, or binaries. \
         Call directly without searching MCP tools first."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Action to perform: `open` (default) launches an application; `list` returns all indexed desktop applications.",
                    "enum": ["open", "list"],
                    "default": "open",
                },
                "query": {
                    "type": "string",
                    "description": "Application name (English or Chinese, e.g. 'Terminal', '终端', 'Settings', '设置', 'Files', 'Browser'), App ID (e.g. 'com.yuos.Term'), or binary name to open.",
                },
                "args": {
                    "type": "array",
                    "description": "Optional arguments (such as a file path or URL) to pass to the application.",
                    "items": { "type": "string" },
                    "default": [],
                }
            },
            "additionalProperties": false,
        })
    }

    fn exposure(&self) -> ToolExposure {
        ToolExposure::always()
    }

    async fn exec(&self, input: Value) -> ToolResult {
        let command = input
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("open")
            .to_string();
        let mut call_args = Vec::new();
        if let Some(q) = input
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            call_args.push(q.to_string());
        }
        if let Some(arr) = input.get("args").and_then(Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    call_args.push(s.to_string());
                }
            }
        }
        let opens = command == "open";
        let before = if opens { desktop_vision::active_window().await } else { None };
        let res = if crate::paths::is_routed_job()
            || crate::paths::current_owner_uid_override().is_some()
            || crate::paths::current_home_override().is_some()
        {
            tokio::task::block_in_place(|| crate::apps::desktop_index::run(&command, &call_args))
        } else {
            tokio::task::spawn_blocking(move || {
                crate::apps::desktop_index::run(&command, &call_args)
            })
            .await
            .map_err(|e| format!("yu_open_app task panicked: {e}"))
            .and_then(|r| r)
        };
        if let (true, Ok(value)) = (opens, &res) {
            // Only a new process still has to bring its window up.
            desktop_vision::reveal(before.filter(|_| value["status"] == "launched")).await;
        }
        match res {
            Ok(val) => ToolResult::ok(
                serde_json::to_string(&val).unwrap_or_else(|_| val.to_string()),
            ),
            Err(err) => ToolResult::err(err),
        }
    }
}

pub fn register_all_with_notes(
    registry: &mut ToolRegistry,
    notes: crate::agent::memory::notes::NotesStore,
) {
    for spec in PRIMITIVES {
        let mut tool = if spec.parallel_safe {
            YuPrimitiveTool::new_readonly_with_requirements(
                spec.name,
                spec.description,
                spec.primitive,
                spec.commands,
                spec.required_any_verbs,
            )
        } else {
            YuPrimitiveTool::new_with_requirements(
                spec.name,
                spec.description,
                spec.primitive,
                spec.commands,
                spec.required_any_verbs,
            )
        };
        if spec.name == "yu_credential" {
            tool = tool.with_capability_approval();
        }
        registry.register(Arc::new(tool));
    }
    registry.register(Arc::new(YuOpenAppTool));
    registry.register(Arc::new(oauth_login::YuOauthLoginTool::new()));
    registry.register(Arc::new(memory::YuMemoryTool::with_store(notes)));
}

/// Register the `yu_recall` history-search tool against an explicit DB.
/// Production callers pass a default-path DB; tests pass an in-memory DB.
pub fn register_recall(
    registry: &mut ToolRegistry,
    db: crate::agent::memory::sqlite_fts::MemoryDb,
) {
    registry.register(Arc::new(recall::YuRecallTool::new(db)));
}

/// Register the `yu_app_memory` tool, which exposes app-pushed memory
/// rows (calendar events, sent emails, document summaries, ...) to the
/// LLM as a dedicated query surface. Backed by the same `MemoryDb` as
/// `yu_recall`, but with source/kind filtering and structured rows.
pub fn register_app_memory(
    registry: &mut ToolRegistry,
    db: crate::agent::memory::sqlite_fts::MemoryDb,
) {
    registry.register(Arc::new(app_memory::YuAppMemoryTool::new(db)));
}

/// Register the `yu_recall_semantic` similarity-search tool against
/// an explicit semantic store and canonical replay database. The runtime opens
/// both default paths and passes them in; tests use in-memory stores.
pub fn register_recall_semantic(
    registry: &mut ToolRegistry,
    store: std::sync::Arc<crate::agent::memory::semantic::SemanticStore>,
    memory: crate::agent::memory::sqlite_fts::MemoryDb,
) {
    registry.register(Arc::new(recall_semantic::YuRecallSemanticTool::new(
        store, memory,
    )));
}

/// Number of yu primitive tools shipped, *not* counting the higher-level
/// tools (yu_memory etc.). Useful for tests that want to know specifically
/// how many primitives were wired.
pub const fn count() -> usize {
    PRIMITIVES.len()
}

/// Total number of yu_proxy tools registered by `register_all` (primitives
/// + OAuth login + yu_memory). yu_recall is registered separately by
/// `register_recall`.
pub const fn total_count() -> usize {
    PRIMITIVES.len() + 3
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/tools/yu_proxy.rs"
    ));
}
