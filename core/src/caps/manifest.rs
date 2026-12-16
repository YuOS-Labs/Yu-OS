//! App manifest — declarative capability requirements.
//!
//! Every app on Yu OS ships an `app.json` in this shape. Apps speak
//! the same vocabulary as the kernel: each operation lists the
//! [`Cap`](super::cap::Cap)s it needs, and the kernel mediates every
//! invocation through that list. There is no implicit access path; if
//! an op doesn't declare a need, it cannot exercise the corresponding
//! verb.
//!
//! ## JSON shape (informal)
//!
//! ```jsonc
//! {
//!   "id": "fs",
//!   "version": "0.2.0",
//!   "name":    "Files",
//!   "summary": "Browse, read, write, and search files.",
//!   "icon":    "📁",
//!   "runtime": "python",
//!   "entry":   "main.py",
//!
//!   "operations": {
//!     "ls": {
//!       "label":   "List files",
//!       "summary": "Show the names of files inside a folder.",
//!       "args": [
//!         { "name": "path", "kind": "path", "required": true }
//!       ],
//!       "needs": [
//!         {
//!           "verb": "fs.meta",
//!           "scope": { "kind": "from-arg", "arg": "path" },
//!           "why":  "Read directory entries to list files."
//!         }
//!       ]
//!     },
//!
//!     "rm": {
//!       "label": "Delete a file",
//!       "args": [ { "name": "path", "kind": "path", "required": true } ],
//!       "needs": [
//!         {
//!           "verb": "fs.delete",
//!           "scope": { "kind": "from-arg", "arg": "path" },
//!           "why":  "Remove the file you specified."
//!         }
//!       ]
//!     }
//!   }
//! }
//! ```
//!
//! ## Key rules enforced by [`Manifest::validate`]
//!
//! - `id` is `[a-z][a-z0-9_-]*` and matches the directory name (the
//!   caller checks the latter).
//! - Every `name`, `label`, `summary`, and `why` must include at least
//!   an English translation.
//! - Every `verb` must be a recognised [`Verb`] (otherwise serde fails
//!   at parse time).
//! - Every `from-arg` scope must reference an arg the operation
//!   actually declares.
//! - `runtime` ∈ {python, node, shell, binary}.
//! - Authors must declare a scope explicitly. There is no implicit
//!   wildcard; `wild` is a separate variant authors opt into knowingly.
//!
//! ## MCP tools
//!
//! An app exposes a long-lived MCP server through its `mcp` block.
//! Each tool inside it has the same `args` + `needs` shape as an
//! operation, so capability gating and audit are identical to the
//! one-shot CLI path. The kernel spawns the server (via the runtime,
//! using `McpService.entry` or the runtime's default `server.<ext>`),
//! runs the MCP handshake, and registers each tool with the agent's
//! [`ToolRegistry`]. See `docs/app-ai-integration.md` §12.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::i18n::LocalizedText;

use super::scope::Scope;

pub const CONFIGURED_AI_MODEL: &str = "configured";

mod objects;
pub use objects::{ObjectResolver, ObjectType};
mod effects;
pub use effects::{EffectKind, EffectRecovery, OperationEffect};
mod desktop;
pub use desktop::{DesktopEntry, GuiEntry, is_valid_gui_entry_name};
mod widgets;
pub use widgets::{Widget, WidgetAction, WidgetSize};

pub(crate) fn valid_widget_link(manifest: &Manifest, uri: &str) -> bool {
    widgets::valid_link(&manifest.id, &manifest.objects, uri)
}

// ---------------------------------------------------------------------------
// Top-level manifest
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    /// Version of the App contract. MCP manifests use version 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<u32>,
    pub name: LocalizedText,
    #[serde(default)]
    pub summary: LocalizedText,
    #[serde(default)]
    pub icon: Option<String>,

    /// Which interpreter the bridge invokes for this app's entry point.
    #[serde(default)]
    pub runtime: Runtime,

    /// Path to the entry file *relative to the app directory*. If
    /// absent the bridge uses the runtime's default (`main.py`,
    /// `main.js`, `main.sh`, `main`).
    #[serde(default)]
    pub entry: Option<String>,

    /// Coarse permissions requested by the app (`network`, `files`, `ai`, ...).
    /// Replaces per-operation and per-tool `needs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<super::permissions::AppPermission>,

    /// Operations the app exposes, keyed by command name. The key is
    /// the verb the agent sees; the body describes its inputs and
    /// capability needs.
    #[serde(default)]
    pub operations: BTreeMap<String, Operation>,

    /// Optional App-owned object types. References identify data; resolution
    /// still invokes a declared operation through the normal App gate.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub objects: BTreeMap<String, ObjectType>,

    /// Optional desktop widget catalog metadata, not an execution surface.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub widgets: BTreeMap<String, Widget>,

    /// AI policy. Required iff any operation declares an `ai.*` need.
    /// Absent means the app cannot exercise any AI verb at all — even
    /// if the user explicitly granted it. Authors describe how much
    /// the app may spend, what prompt origins it accepts, and which
    /// safety profile it expects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<AiPolicy>,

    /// The single MCP-first App service contract, and the only place a
    /// manifest may declare agent-callable tools. Absent means the app
    /// is human-only. See [`McpService`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<McpService>,

    /// Optional desktop GUI surface. Presence of this block is the
    /// single signal that the app wants a graphical entry: at
    /// `yu app install` the kernel emits a
    /// `/usr/share/applications/com.yuos.<Id>.desktop` launcher whose
    /// `Exec` routes through `yu app <id> <exec>` so the GUI process is
    /// kernel-spawned (identity/audit/consent apply exactly as they do
    /// for the headless path). Absent means the app is CLI/agent-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<Desktop>,

    /// Exact `<app-id>/<tool>` MCP tools this App may call through the
    /// App Gateway. The target must also list this App in that tool's
    /// `app_access.callers`; either side alone grants nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub app_calls: Vec<String>,

    /// Free-form dependency declarations consumed by the bridge's package
    /// resolver.
    #[serde(default)]
    pub dependencies: serde_json::Value,
}

// ---------------------------------------------------------------------------
// AI policy
// ---------------------------------------------------------------------------

/// App AI input policy. Model selection and monthly budgets belong to the
/// owner, not this declaration.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AiPolicy {
    /// Safety profile applied to every call. `strict` and `standard`
    /// both run prompt-secret redaction (the kernel scrubs obvious
    /// API keys / tokens / PEM blocks before the prompt reaches the
    /// provider); `minimal` disables redaction and runs in
    /// audit-only mode. The owner can lower a profile per-call with
    /// `ai.bypass`; the app cannot.
    ///
    /// Reserved tiers — additional pipeline stages (injection
    /// detection, response-side redaction, classifier-driven
    /// human-in-the-loop review) may be added later without
    /// renaming the variants. Apps should declare the tier they
    /// *intend*; the kernel decides what runs inside it.
    #[serde(default)]
    pub safety: AiSafety,

    /// Which prompt origins the app expects to handle. The kernel
    /// rejects calls whose declared `origin` is not in this list.
    /// Defaults to `["trusted"]` — apps must opt in to receiving
    /// external content.
    #[serde(default = "default_origins")]
    pub origins: Vec<PromptOrigin>,

    /// Allowlist of standalone legacy catalog operations (never model tools).
    /// Each entry must be a known tool in
    /// `crate::ai::tools::CATALOG`; unknown names are rejected at
    /// install time so a typo can never reach the gate.
    ///
    /// The kernel still gates each actual tool call on the underlying
    /// `needs` (e.g. `fs.read`). The default empty list exposes no catalog
    /// operations; App-owned model functions use the chat request instead.
    #[serde(default)]
    pub tools: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum AiSafety {
    /// Prompt-secret redaction enabled. Default for any app
    /// handling external content. Reserved as the home for
    /// stricter pipeline stages added in future releases.
    #[default]
    Strict,
    /// Prompt-secret redaction enabled. Same scrub set as `strict`
    /// today; behaves as a distinct tier so future stricter stages
    /// can land in `strict` without renaming.
    Standard,
    /// Audit-only. Redaction disabled. Reserved for fully trusted
    /// system apps; user must confirm at install time.
    Minimal,
}

/// Where the prompt content originated. Carrying this on every AI
/// call gives the kernel a stable signal for downstream policy
/// decisions (auditing, origin-allowlists in the manifest, and
/// future safety stages that may treat external content more
/// strictly than developer-authored prompts).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PromptOrigin {
    /// Prompt is fully authored by the app developer.
    Trusted,
    /// Prompt contains text the user typed in this session.
    UserInput,
    /// Prompt contains content fetched from outside (email body, web
    /// page, file contents, another agent's output). Apps must opt
    /// in to receiving this origin via `ai.origins[]`.
    ExternalContent,
}

fn default_origins() -> Vec<PromptOrigin> {
    vec![PromptOrigin::Trusted]
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    #[default]
    Python,
    Node,
    Shell,
    Binary,
}

impl Runtime {
    /// Stable lowercase name, matching the manifest wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Runtime::Python => "python",
            Runtime::Node => "node",
            Runtime::Shell => "shell",
            Runtime::Binary => "binary",
        }
    }

    /// Default entry file for this runtime. Platform-aware: Windows
    /// gets `.bat` / `.exe` so packaged apps can ship a single
    /// manifest that works on every OS.
    pub fn default_entry(self) -> &'static str {
        match self {
            Runtime::Python => "main.py",
            Runtime::Node => "main.js",
            Runtime::Shell => {
                if cfg!(windows) {
                    "main.bat"
                } else {
                    "main.sh"
                }
            }
            Runtime::Binary => {
                if cfg!(windows) {
                    "main.exe"
                } else {
                    "main"
                }
            }
        }
    }

    /// Default entry file for an app's long-lived MCP server. Lives
    /// alongside `default_entry()` (the one-shot CLI entry) so an app
    /// can ship both surfaces without naming them by hand.
    pub fn default_mcp_entry(self) -> &'static str {
        match self {
            Runtime::Python => "server.py",
            Runtime::Node => "server.js",
            Runtime::Shell => {
                if cfg!(windows) {
                    "server.bat"
                } else {
                    "server.sh"
                }
            }
            Runtime::Binary => {
                if cfg!(windows) {
                    "server.exe"
                } else {
                    "server"
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Operations
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub label: LocalizedText,
    #[serde(default)]
    pub summary: LocalizedText,
    /// Forward piped caller input to this operation. Interactive stdin is
    /// still closed so agent and desktop launches cannot block on a prompt.
    #[serde(default)]
    pub stdin: bool,
    /// Declared input parameters. Order is significant for the UI.
    #[serde(default)]
    pub args: Vec<Arg>,
    /// App-declared expected effects, not authorization or observed changes.
    /// Empty means effects have not been described.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<OperationEffect>,
}

#[derive(Clone, Debug)]
pub struct EffectiveCall {
    pub values: BTreeMap<String, serde_json::Value>,
    pub defaulted: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arg {
    /// Identifier referenced by `from-arg` scope bindings.
    pub name: String,
    /// What kind of value this arg holds; the UI uses this to pick a
    /// widget and to validate the input.
    pub kind: ArgKind,
    /// How the value is bound on the one-shot CLI. Omitted booleans use flag
    /// binding; every other omitted binding is positional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<ArgBinding>,
    #[serde(default)]
    pub required: bool,
    /// Make this argument required only when another effective argument
    /// satisfies the declared condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_when: Option<NeedCondition>,
    /// Bind every occurrence in order and expose the value as a JSON array.
    #[serde(default)]
    pub repeatable: bool,
    /// Optional closed set of accepted scalar values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<serde_json::Value>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_null_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub default: Option<serde_json::Value>,
    /// Human-readable help. Optional.
    #[serde(default)]
    pub label: LocalizedText,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ArgKind {
    /// Filesystem path. Matches [`Scope::Path`] when used in a scope.
    Path,
    /// `host[:port]`. Matches [`Scope::Host`].
    Host,
    /// Arbitrary named resource. Matches [`Scope::Name`].
    Name,
    /// Free-form text — not bindable to a scope.
    Text,
    /// Numeric input.
    Number,
    /// Integer input.
    Integer,
    /// Boolean toggle.
    Bool,
    /// Arbitrary JSON value — not bindable to a scope.
    Json,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ArgBinding {
    #[default]
    Positional,
    Flag,
}

impl ArgBinding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Positional => "positional",
            Self::Flag => "flag",
        }
    }
}

impl Arg {
    pub fn effective_binding(&self) -> ArgBinding {
        self.binding.unwrap_or_else(|| {
            if self.kind == ArgKind::Bool {
                ArgBinding::Flag
            } else {
                ArgBinding::Positional
            }
        })
    }

    fn accepts_value(&self, value: &serde_json::Value) -> bool {
        if self.repeatable {
            value
                .as_array()
                .is_some_and(|values| values.iter().all(|value| self.accepts_scalar(value)))
        } else {
            self.accepts_scalar(value)
        }
    }

    fn accepts_scalar(&self, value: &serde_json::Value) -> bool {
        self.kind.accepts_default(value)
            && (self.choices.is_empty() || self.choices.contains(value))
    }
}

fn deserialize_non_null_default<'de, D>(
    deserializer: D,
) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if value.is_null() {
        return Err(serde::de::Error::custom(
            "`default` cannot be null; omit it when there is no default",
        ));
    }
    Ok(Some(value))
}

impl ArgKind {
    /// Returns true if values of this kind can populate a [`Scope`].
    pub fn binds_to_scope(self) -> bool {
        matches!(self, ArgKind::Path | ArgKind::Host | ArgKind::Name)
    }

    fn accepts_default(self, value: &serde_json::Value) -> bool {
        match self {
            ArgKind::Path | ArgKind::Host | ArgKind::Name | ArgKind::Text => value.is_string(),
            ArgKind::Number => value.is_number(),
            ArgKind::Integer => value.as_i64().is_some() || value.as_u64().is_some(),
            ArgKind::Bool => value.is_boolean(),
            ArgKind::Json => !value.is_null(),
        }
    }
}

fn apply_arg_defaults(
    declarations: &[Arg],
    values: &mut BTreeMap<String, serde_json::Value>,
) -> Result<Vec<String>, String> {
    let mut applied = Vec::new();
    for declaration in declarations {
        if values.contains_key(&declaration.name) {
            continue;
        }
        let value = declaration.default.clone();
        if let Some(value) = value {
            values.insert(declaration.name.clone(), value);
            applied.push(declaration.name.clone());
        }
    }
    Ok(applied)
}

pub(crate) fn resolve_effective_args(
    declarations: &[Arg],
    supplied: &BTreeMap<String, serde_json::Value>,
    paths: Option<&super::args::PathContext>,
) -> Result<(BTreeMap<String, serde_json::Value>, Vec<String>), String> {
    let mut values = supplied.clone();
    let defaulted = apply_arg_defaults(declarations, &mut values)?;
    if let Some(disallowed) = declarations.iter().find(|declaration| {
        declaration.required_when.as_ref().is_some_and(|condition| {
            !condition_applies(Some(condition), &values) && values.contains_key(&declaration.name)
        })
    }) {
        return Err(format!(
            "argument `{}` is only accepted when required_when applies",
            disallowed.name
        ));
    }
    if let Some(required) = declarations.iter().find(|declaration| {
        argument_is_required(declaration, &values) && !values.contains_key(&declaration.name)
    }) {
        return Err(format!("argument `{}` is required", required.name));
    }
    for declaration in declarations {
        if declaration.kind == ArgKind::Bool
            && declaration.required_when.is_none()
            && !values.contains_key(&declaration.name)
        {
            values.insert(declaration.name.clone(), serde_json::Value::Bool(false));
        }
    }
    super::args::validate_bound_args(declarations, &values)?;
    if let Some(paths) = paths {
        super::args::resolve_path_args(declarations, &mut values, paths)?;
    }
    Ok((values, defaulted))
}

pub(crate) fn argument_is_required(
    declaration: &Arg,
    values: &BTreeMap<String, serde_json::Value>,
) -> bool {
    declaration.required
        || declaration
            .required_when
            .as_ref()
            .is_some_and(|condition| condition_applies(Some(condition), values))
}

// ---------------------------------------------------------------------------
// McpService — long-lived agent-driven tools
// ---------------------------------------------------------------------------

/// Declares the long-lived MCP server the app launches when an agent
/// needs its tools. The agent attaches to this server through the
/// kernel's MCP bridge; every `tools/call` it makes is caps-gated
/// using the manifest's per-tool `needs[]` and audited the same way
/// `yu ai chat` is.
///
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpService {
    /// Path to the MCP server entry file, relative to the app
    /// directory. If absent, the kernel uses
    /// [`Runtime::default_mcp_entry`].
    #[serde(default)]
    pub entry: Option<String>,

    /// Wire protocol. Only `stdio` is supported today (matches the
    /// kernel's [`mcp::transport::StdioTransport`]).
    #[serde(default)]
    pub transport: McpTransport,

    /// How long the App service remains available.
    #[serde(default)]
    pub lifecycle: McpLifecycle,

    /// Legacy exposure switches retained for signed manifest compatibility.
    #[serde(default)]
    pub access: McpAccess,

    /// Tools the app advertises through this service. The list is
    /// authoritative: the kernel only forwards `tools/call` requests
    /// for names that appear here, and runs the declared `needs[]` as
    /// the cap gate before forwarding.
    #[serde(default)]
    pub tools: Vec<McpTool>,
}

/// Wire protocol for [`McpService`]. Stdio is the de-facto MCP default
/// and the one our integration already implements.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum McpTransport {
    #[default]
    Stdio,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum McpLifecycle {
    /// Start on first use and stop after the host's idle deadline.
    #[default]
    Lazy,
    /// Keep one owner-scoped instance running across Agent sessions.
    AlwaysOn,
    /// Keep the service only while its desktop App is running.
    WhileAppRunning,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct McpAccess {
    /// The owner-scoped system Agent may discover and call this service.
    #[serde(default = "default_mcp_system_agent")]
    pub system_agent: bool,
    /// Ignored; retained so previously signed manifests still parse.
    #[serde(default)]
    pub external_agents: bool,
}

impl Default for McpAccess {
    fn default() -> Self {
        Self {
            system_agent: true,
            external_agents: false,
        }
    }
}

fn default_mcp_system_agent() -> bool {
    true
}

/// One MCP-callable tool the app exposes through its [`McpService`].
///
/// Mirrors [`Operation`] field-for-field on purpose: `args` + `needs`
/// drive both the agent's view (auto-generated JSON Schema for the
/// model) and the kernel's enforcement (cap resolution at call time).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpTool {
    /// Globally unique tool name. Convention: `<app_id>.<verb>`
    /// (e.g. `kv.get`). Must match `[a-z][a-z0-9._-]*` and be unique
    /// within the service.
    pub name: String,

    /// One-line description surfaced to the model and to
    /// `yu app tool list`.
    pub summary: LocalizedText,

    /// Declared input parameters.
    #[serde(default)]
    pub args: Vec<Arg>,

    /// App-declared expectations; never execution or recovery authority.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<OperationEffect>,
    /// Other Apps allowed to call this exact tool. Absent means no App
    /// may call it; the System Agent path is governed by `mcp.access`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_access: Option<McpAppAccess>,
}

/// Target-side opt-in for App→App calls to one MCP tool.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct McpAppAccess {
    /// App ids allowed to call the tool, or exactly `["*"]` for every
    /// installed App that declares the call. The caller identity comes
    /// from its verified package, never from the request.
    pub callers: Vec<String>,
    /// Names of caller assertions the tool accepts in its call context.
    /// They are statements by the verified caller App, not facts the OS
    /// checked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assertions: Vec<String>,
}

pub const APP_ACCESS_ANY_CALLER: &str = "*";
pub const MAX_APP_CALL_ASSERTIONS: usize = 8;

impl McpAppAccess {
    pub fn admits(&self, caller: &str) -> bool {
        self.callers
            .iter()
            .any(|entry| entry == APP_ACCESS_ANY_CALLER || entry == caller)
    }
}
pub const MAX_APP_CALL_ASSERTION_BYTES: usize = 512;

pub fn is_valid_app_call_assertion_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('a'..='z'))
        && name.len() <= 64
        && chars.all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_'))
}

// ---------------------------------------------------------------------------
// Desktop GUI surface
// ---------------------------------------------------------------------------

/// Desktop GUI surface for an app.
///
/// Declaring this block is the single lever a developer uses to say "I
/// want a graphical entry". It does **not** wrap a UI toolkit — the app
/// draws its own window in whatever toolkit/language it likes ("World
/// A"). The block only drives `.desktop` launcher generation at install
/// time and the kernel's long-lived `--gui` launch path.
///
/// The generated launcher's `Exec` is
/// `yu app <id> <exec> %F`, so the GUI is kernel-spawned and inherits
/// the same `YUOS_APP_ID` identity, audit, and consent machinery as the
/// headless operation path. A hand-written `.desktop` that ran the app
/// binary directly would bypass that — hence generation is mandatory.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Desktop {
    #[serde(default = "default_desktop_exec")]
    pub exec: String,

    #[serde(
        default,
        deserialize_with = "desktop::deserialize_present",
        skip_serializing_if = "Option::is_none"
    )]
    pub entry: Option<String>,

    /// Additional named GUI surfaces sharing this App's identity.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub entries: BTreeMap<String, DesktopEntry>,

    /// Display name for the launcher entry. Falls back to the
    /// manifest's top-level `name` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<LocalizedText>,

    /// Icon name (freedesktop icon-theme lookup) or absolute path.
    /// Falls back to the manifest's top-level `icon`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,

    /// Freedesktop menu categories. `YuOS` is prepended automatically
    /// at generation time, so apps only list their own (`Utility`,
    /// `Development`, ...).
    #[serde(default)]
    pub categories: Vec<String>,

    /// MIME types this app can open, surfaced as file associations in
    /// the generated launcher.
    #[serde(default)]
    pub mime_types: Vec<String>,

    /// Whether the launcher should reuse a running instance instead of
    /// spawning a second process. Surfaced as `SingleMainWindow=true`.
    #[serde(default)]
    pub single_instance: bool,

    /// Admit panel layout presentation environment for this GUI. This
    /// confers no display, LayerShell or capability authority.
    #[serde(default)]
    pub panel_applet: bool,
}

fn default_desktop_exec() -> String {
    "--gui".to_string()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum NeedCondition {
    ArgPresent {
        arg: String,
    },
    ArgEquals {
        arg: String,
        value: serde_json::Value,
    },
    ArgNotEquals {
        arg: String,
        value: serde_json::Value,
    },
}

#[derive(Deserialize)]
#[serde(tag = "kind")]
enum NeedConditionWire {
    #[serde(rename = "arg-present")]
    Present { arg: String },
    #[serde(rename = "arg-equals")]
    Equals {
        arg: String,
        value: serde_json::Value,
    },
    #[serde(rename = "arg-not-equals")]
    NotEquals {
        arg: String,
        value: serde_json::Value,
    },
}

fn reject_unknown_tagged_fields<E>(
    value: &serde_json::Value,
    fields_by_kind: &'static [(&'static str, &'static [&'static str])],
) -> Result<(), E>
where
    E: serde::de::Error,
{
    let Some(object) = value.as_object() else {
        return Ok(());
    };
    let Some(kind) = object.get("kind").and_then(serde_json::Value::as_str) else {
        return Ok(());
    };
    let Some((_, allowed)) = fields_by_kind
        .iter()
        .find(|(candidate, _)| *candidate == kind)
    else {
        return Ok(());
    };
    if let Some(field) = object
        .keys()
        .find(|field| field.as_str() != "kind" && !allowed.contains(&field.as_str()))
    {
        return Err(E::unknown_field(field, allowed));
    }
    Ok(())
}

impl<'de> Deserialize<'de> for NeedCondition {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        reject_unknown_tagged_fields::<D::Error>(
            &value,
            &[
                ("arg-present", &["arg"]),
                ("arg-equals", &["arg", "value"]),
                ("arg-not-equals", &["arg", "value"]),
            ],
        )?;
        let wire: NeedConditionWire =
            serde_json::from_value(value).map_err(serde::de::Error::custom)?;
        Ok(match wire {
            NeedConditionWire::Present { arg } => Self::ArgPresent { arg },
            NeedConditionWire::Equals { arg, value } => Self::ArgEquals { arg, value },
            NeedConditionWire::NotEquals { arg, value } => Self::ArgNotEquals { arg, value },
        })
    }
}

// ---------------------------------------------------------------------------
// Parsing & validation
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid manifest id `{0}`: must match [a-z][a-z0-9_-]*")]
    InvalidId(String),
    #[error("manifest App call declaration: {0}")]
    AppCallInvalid(String),
    #[error("invalid operation key `{0}`: must match [a-z][a-z0-9_.]*")]
    InvalidOperationKey(String),
    #[error("object type `{object_type}`: {detail}")]
    ObjectInvalid { object_type: String, detail: String },
    #[error("widget `{widget}`: {detail}")]
    WidgetInvalid {
        widget: String,
        detail: &'static str,
    },
    #[error("operation `{operation}` effect declaration: {detail}")]
    EffectInvalid { operation: String, detail: String },
    #[error("operation `{op}`: arg `{arg}` declared twice")]
    DuplicateArg { op: String, arg: String },
    #[error("operation `{op}`: arg `{arg}` default is invalid: {detail}")]
    ArgDefaultInvalid {
        op: String,
        arg: String,
        detail: String,
    },
    #[error("operation `{op}`: need #{idx} references undeclared arg `{arg}`")]
    NeedRefsUndeclaredArg { op: String, idx: usize, arg: String },
    #[error(
        "operation `{op}`: need #{idx} (verb `{verb}`) binds to arg `{arg}` of kind \
         `{kind:?}` which cannot populate a scope (expected path/host/name)"
    )]
    NeedArgKindMismatch {
        op: String,
        idx: usize,
        verb: String,
        arg: String,
        kind: ArgKind,
    },
    #[error("operation `{op}`: need #{idx}: {detail}")]
    NeedInvalid {
        op: String,
        idx: usize,
        detail: String,
    },
    #[error("operation `{op}`: {field}: {detail}")]
    LocalizedTextInvalid {
        op: String,
        field: &'static str,
        detail: String,
    },
    #[error("manifest field `{field}`: {detail}")]
    TopLevelTextInvalid { field: &'static str, detail: String },
    #[error(
        "operation `{op}`: need #{idx} (verb `{verb}`) is an AI verb but the manifest \
         has no `ai` block — declare one with budget, safety, and origins"
    )]
    AiNeedMissingPolicy {
        op: String,
        idx: usize,
        verb: String,
    },
    #[error(
        "manifest `ai` block: `origins` list is empty — at least one of \
         `trusted`, `user-input`, `external-content` is required"
    )]
    AiPolicyNoOrigins,
    #[error(
        "manifest field `{field}`: apps cannot request `ai.bypass`; it is \
         reserved for the device owner"
    )]
    AiBypassNotAllowedForApps { field: &'static str },
    #[error(
        "manifest `ai.tools[]`: unknown tool `{name}` — not in the kernel \
         catalog. Run `yu ai tools` to list known tools."
    )]
    AiUnknownTool { name: String },
    #[error("manifest `ai.tools[]`: tool `{name}` declared twice")]
    AiDuplicateTool { name: String },
    #[error("manifest `mcp` requires `schema_version: 2`")]
    McpSchemaVersion,
    #[error("manifest `mcp.tools` must contain at least one tool")]
    McpNoTools,
    #[error("manifest field `session` was removed; declare the service under `mcp`")]
    RemovedSessionField,
    #[error("mcp tool `{tool}`: name must match [a-z][a-z0-9._-]* — got `{tool}`")]
    McpToolInvalidName { tool: String },
    #[error("mcp tool `{name}` declared twice")]
    McpDuplicateTool { name: String },
    #[error("mcp tool `{tool}`: arg `{arg}` declared twice")]
    McpDuplicateArg { tool: String, arg: String },
    #[error("mcp tool `{tool}`: arg `{arg}` default is invalid: {detail}")]
    McpArgDefaultInvalid {
        tool: String,
        arg: String,
        detail: String,
    },
    #[error("mcp tool `{tool}`: need #{idx} references undeclared arg `{arg}`")]
    McpNeedRefsUndeclaredArg {
        tool: String,
        idx: usize,
        arg: String,
    },
    #[error(
        "mcp tool `{tool}`: need #{idx} (verb `{verb}`) binds to arg `{arg}` of \
         kind `{kind:?}` which cannot populate a scope (expected path/host/name)"
    )]
    McpNeedArgKindMismatch {
        tool: String,
        idx: usize,
        verb: String,
        arg: String,
        kind: ArgKind,
    },
    #[error("mcp tool `{tool}`: need #{idx}: {detail}")]
    McpNeedInvalid {
        tool: String,
        idx: usize,
        detail: String,
    },
    #[error("mcp tool `{tool}`: {field}: {detail}")]
    McpLocalizedTextInvalid {
        tool: String,
        field: &'static str,
        detail: String,
    },
    #[error(
        "mcp tool `{tool}`: need #{idx} (verb `{verb}`) is an AI verb but the \
         manifest has no `ai` block — declare one with budget, safety, and origins"
    )]
    McpAiNeedMissingPolicy {
        tool: String,
        idx: usize,
        verb: String,
    },
    #[error("manifest `desktop` block: {field}: {detail}")]
    DesktopInvalid { field: &'static str, detail: String },
}

fn validate_arg_defaults(args: &[Arg], enforce_cli_layout: bool) -> Result<(), (String, String)> {
    if enforce_cli_layout {
        let optional_gap = args.iter().any(|arg| {
            arg.effective_binding() == ArgBinding::Positional
                && !arg.required
                && arg.default.is_none()
        });
        if optional_gap {
            if let Some(defaulted) = args.iter().find(|arg| {
                arg.effective_binding() == ArgBinding::Positional && arg.default.is_some()
            }) {
                return Err((
                    defaulted.name.clone(),
                    "defaulted and omitted optional positional arguments cannot be mixed"
                        .to_string(),
                ));
            }
        }
    }
    for (index, arg) in args.iter().enumerate() {
        if arg.repeatable && arg.kind == ArgKind::Bool {
            return Err((
                arg.name.clone(),
                "repeatable boolean arguments are ambiguous".to_string(),
            ));
        }
        if enforce_cli_layout
            && arg.repeatable
            && arg.effective_binding() == ArgBinding::Positional
            && args[index + 1..]
                .iter()
                .any(|later| later.effective_binding() == ArgBinding::Positional)
        {
            return Err((
                arg.name.clone(),
                "a repeatable positional argument must be the final positional argument"
                    .to_string(),
            ));
        }
        if !arg.choices.is_empty() {
            for choice in &arg.choices {
                if !arg.kind.accepts_default(choice) {
                    return Err((
                        arg.name.clone(),
                        format!("choice does not match arg kind `{:?}`", arg.kind),
                    ));
                }
            }
            if arg
                .choices
                .iter()
                .enumerate()
                .any(|(index, choice)| arg.choices[index + 1..].contains(choice))
            {
                return Err((arg.name.clone(), "choices must be unique".to_string()));
            }
        }
        if enforce_cli_layout
            && arg.effective_binding() == ArgBinding::Positional
            && !arg.required
            && args[index + 1..]
                .iter()
                .any(|later| later.effective_binding() == ArgBinding::Positional && later.required)
        {
            return Err((
                arg.name.clone(),
                "optional positional arguments cannot precede required positional arguments"
                    .to_string(),
            ));
        }
        if arg.required && arg.default.is_some() {
            return Err((
                arg.name.clone(),
                "required arguments cannot declare defaults".to_string(),
            ));
        }
        if enforce_cli_layout
            && arg.effective_binding() == ArgBinding::Positional
            && arg.default.is_some()
            && args[index + 1..]
                .iter()
                .any(|later| later.effective_binding() == ArgBinding::Positional && later.required)
        {
            return Err((
                arg.name.clone(),
                "defaulted arguments must follow all required arguments".to_string(),
            ));
        }
        if let Some(default) = &arg.default {
            if !arg.accepts_value(default) {
                return Err((
                    arg.name.clone(),
                    format!(
                        "value does not match arg kind `{:?}`, repeatability, or choices",
                        arg.kind
                    ),
                ));
            }
        }
    }
    Ok(())
}

impl Manifest {
    /// Resolve an MCP-only public command without executing or reading App code.
    pub fn mcp_tool_for_command(&self, command: &str) -> Result<&McpTool, String> {
        let service = self
            .mcp
            .as_ref()
            .ok_or_else(|| format!("App `{}` exposes no MCP service", self.id))?;
        let expected = format!("{}.{command}", self.id);
        let mut matches = service.tools.iter().filter(|tool| tool.name == expected);
        let tool = matches
            .next()
            .ok_or_else(|| format!("unknown command: no MCP tool `{expected}`"))?;
        if matches.next().is_some() {
            return Err(format!(
                "ambiguous command: multiple MCP tools named `{expected}`"
            ));
        }
        Ok(tool)
    }

    /// Parse a manifest from JSON text.
    pub fn from_json(s: &str) -> Result<Self, ManifestError> {
        let value: serde_json::Value = serde_json::from_str(s)?;
        if value
            .as_object()
            .is_some_and(|object| object.contains_key("session"))
        {
            return Err(ManifestError::RemovedSessionField);
        }
        let m: Manifest = serde_json::from_value(value)?;
        m.validate()?;
        Ok(m)
    }

    /// Verify every entry in `ai.tools[]` exists in the kernel
    /// catalog. The caller passes the catalog (typically
    /// `crate::ai::tools::list_names()`) so this module stays free
    /// of the `ai` dependency. No-op if the manifest has no `ai`
    /// block or an empty allowlist.
    pub fn validate_tools_against_catalog(&self, catalog: &[&str]) -> Result<(), ManifestError> {
        let Some(policy) = self.ai.as_ref() else {
            return Ok(());
        };
        for name in &policy.tools {
            if !catalog.contains(&name.as_str()) {
                return Err(ManifestError::AiUnknownTool { name: name.clone() });
            }
        }
        Ok(())
    }

    /// Parse one `app_calls` entry into `(app_id, tool)`.
    pub fn parse_app_call(entry: &str) -> Option<(&str, &str)> {
        let (app, tool) = entry.split_once('/')?;
        (is_valid_id(app) && is_valid_mcp_tool_name(tool)).then_some((app, tool))
    }

    /// Whether this App declared a call to exactly `app/tool`.
    pub fn declares_app_call(&self, app: &str, tool: &str) -> bool {
        self.app_calls
            .iter()
            .any(|entry| Self::parse_app_call(entry) == Some((app, tool)))
    }

    fn validate_app_calls(&self) -> Result<(), ManifestError> {
        let mut seen = std::collections::BTreeSet::new();
        for entry in &self.app_calls {
            let Some((app, _)) = Self::parse_app_call(entry) else {
                return Err(ManifestError::AppCallInvalid(format!(
                    "`app_calls` entry `{entry}` must be `<app-id>/<tool>`"
                )));
            };
            if app == self.id {
                return Err(ManifestError::AppCallInvalid(format!(
                    "`app_calls` entry `{entry}` targets this App"
                )));
            }
            if !seen.insert(entry.as_str()) {
                return Err(ManifestError::AppCallInvalid(format!(
                    "`app_calls` entry `{entry}` declared twice"
                )));
            }
        }
        for tool in self.mcp.iter().flat_map(|service| &service.tools) {
            let Some(access) = &tool.app_access else {
                continue;
            };
            if access.callers.is_empty() {
                return Err(ManifestError::AppCallInvalid(format!(
                    "tool `{}` app_access.callers must not be empty",
                    tool.name
                )));
            }
            let any = access
                .callers
                .iter()
                .any(|caller| caller == APP_ACCESS_ANY_CALLER);
            if any && access.callers.len() != 1 {
                return Err(ManifestError::AppCallInvalid(format!(
                    "tool `{}` app_access.callers `*` must be the only entry",
                    tool.name
                )));
            }
            for caller in access.callers.iter().filter(|_| !any) {
                if !is_valid_id(caller) || caller == &self.id {
                    return Err(ManifestError::AppCallInvalid(format!(
                        "tool `{}` app_access caller `{caller}` is invalid",
                        tool.name
                    )));
                }
            }
            if access.assertions.len() > MAX_APP_CALL_ASSERTIONS
                || !access
                    .assertions
                    .iter()
                    .all(|name| is_valid_app_call_assertion_name(name))
            {
                return Err(ManifestError::AppCallInvalid(format!(
                    "tool `{}` app_access.assertions must be at most {MAX_APP_CALL_ASSERTIONS} names matching [a-z][a-z0-9_]*",
                    tool.name
                )));
            }
        }
        Ok(())
    }

    /// Declared coarse permissions for this manifest.
    pub fn effective_permissions(&self) -> Vec<super::permissions::AppPermission> {
        self.permissions.clone()
    }

    /// Expand the always-allowed sandbox defaults plus `granted` coarse permissions
    /// into the concrete internal [`super::cap::CapSet`] for `home`.
    pub fn expand_coarse_caps(
        &self,
        home: &std::path::Path,
        granted: &[super::permissions::AppPermission],
    ) -> super::cap::CapSet {
        let mut caps = super::permissions::always_allowed_caps(&self.id, home);
        for &perm in granted {
            for cap in perm.expand_caps(home) {
                caps.insert(cap);
            }
        }
        for entry in &self.app_calls {
            caps.insert(super::cap::Cap::new(
                super::verb::Verb::IPC_INVOKE,
                super::scope::Scope::name(entry.clone()),
            ));
        }
        caps
    }

    /// Validate the manifest's invariants. Called automatically by
    /// [`from_json`].
    pub fn validate(&self) -> Result<(), ManifestError> {
        if !is_valid_id(&self.id) {
            return Err(ManifestError::InvalidId(self.id.clone()));
        }
        let mut seen_permissions = std::collections::BTreeSet::new();
        for &perm in &self.permissions {
            if !seen_permissions.insert(perm) {
                return Err(ManifestError::TopLevelTextInvalid {
                    field: "permissions",
                    detail: format!("permission `{perm}` declared twice"),
                });
            }
        }
        if self.mcp.is_some() && self.schema_version != Some(2) {
            return Err(ManifestError::McpSchemaVersion);
        }
        if let Some(service) = &self.mcp {
            if service.tools.is_empty() {
                return Err(ManifestError::McpNoTools);
            }
        }
        self.validate_app_calls()?;
        self.name
            .validate()
            .map_err(|d| ManifestError::TopLevelTextInvalid {
                field: "name",
                detail: d,
            })?;

        if let Some(policy) = &self.ai {
            if policy.origins.is_empty() {
                return Err(ManifestError::AiPolicyNoOrigins);
            }
            let mut seen = std::collections::BTreeSet::new();
            for name in &policy.tools {
                if !seen.insert(name.as_str()) {
                    return Err(ManifestError::AiDuplicateTool { name: name.clone() });
                }
            }
        }

        for (op_name, op) in &self.operations {
            if !is_valid_operation_key(op_name) {
                return Err(ManifestError::InvalidOperationKey(op_name.clone()));
            }
            op.label
                .validate()
                .map_err(|d| ManifestError::LocalizedTextInvalid {
                    op: op_name.clone(),
                    field: "label",
                    detail: d,
                })?;
            let mut seen_args: BTreeMap<&str, &Arg> = BTreeMap::new();
            for arg in &op.args {
                if seen_args.insert(arg.name.as_str(), arg).is_some() {
                    return Err(ManifestError::DuplicateArg {
                        op: op_name.clone(),
                        arg: arg.name.clone(),
                    });
                }
            }
            if let Err((arg, detail)) = validate_arg_defaults(&op.args, true) {
                return Err(ManifestError::ArgDefaultInvalid {
                    op: op_name.clone(),
                    arg,
                    detail,
                });
            }
            for (index, arg) in op.args.iter().enumerate() {
                if let Some(condition) = &arg.required_when {
                    validate_required_when(arg, condition, index, &op.args, &seen_args).map_err(
                        |detail| ManifestError::ArgDefaultInvalid {
                            op: op_name.clone(),
                            arg: arg.name.clone(),
                            detail,
                        },
                    )?;
                }
            }
        }

        if let Some(service) = self.mcp.as_ref() {
            let mut seen_tools: std::collections::BTreeSet<&str> =
                std::collections::BTreeSet::new();
            for tool in &service.tools {
                if !is_valid_mcp_tool_name(&tool.name) {
                    return Err(ManifestError::McpToolInvalidName {
                        tool: tool.name.clone(),
                    });
                }
                if !seen_tools.insert(tool.name.as_str()) {
                    return Err(ManifestError::McpDuplicateTool {
                        name: tool.name.clone(),
                    });
                }
                tool.summary
                    .validate()
                    .map_err(|d| ManifestError::McpLocalizedTextInvalid {
                        tool: tool.name.clone(),
                        field: "summary",
                        detail: d,
                    })?;

                let mut seen_args: BTreeMap<&str, &Arg> = BTreeMap::new();
                for arg in &tool.args {
                    if seen_args.insert(arg.name.as_str(), arg).is_some() {
                        return Err(ManifestError::McpDuplicateArg {
                            tool: tool.name.clone(),
                            arg: arg.name.clone(),
                        });
                    }
                }
                if let Err((arg, detail)) = validate_arg_defaults(&tool.args, false) {
                    return Err(ManifestError::McpArgDefaultInvalid {
                        tool: tool.name.clone(),
                        arg,
                        detail,
                    });
                }
                for (index, arg) in tool.args.iter().enumerate() {
                    if let Some(condition) = &arg.required_when {
                        validate_required_when(arg, condition, index, &tool.args, &seen_args)
                            .map_err(|detail| ManifestError::McpArgDefaultInvalid {
                                tool: tool.name.clone(),
                                arg: arg.name.clone(),
                                detail,
                            })?;
                    }
                }
            }
        }

        if let Some(desktop) = &self.desktop {
            if let Some(name) = &desktop.name {
                name.validate().map_err(|d| ManifestError::DesktopInvalid {
                    field: "name",
                    detail: d,
                })?;
            }
            // `exec` and `icon` land verbatim on `.desktop` lines, so
            // reject control characters (newlines especially — they
            // could inject extra desktop-entry keys).
            if desktop.exec.trim().is_empty() {
                return Err(ManifestError::DesktopInvalid {
                    field: "exec",
                    detail: "must not be empty".into(),
                });
            }
            if desktop.exec.chars().any(|c| c.is_control()) {
                return Err(ManifestError::DesktopInvalid {
                    field: "exec",
                    detail: "must not contain control characters".into(),
                });
            }
            if let Some(icon) = &desktop.icon {
                if icon.chars().any(|c| c.is_control()) {
                    return Err(ManifestError::DesktopInvalid {
                        field: "icon",
                        detail: "must not contain control characters".into(),
                    });
                }
            }
            // `;` is the freedesktop list separator; a value containing
            // it (or a control char) would corrupt the generated file.
            for cat in &desktop.categories {
                if cat.is_empty() || cat.contains(';') || cat.chars().any(|c| c.is_control()) {
                    return Err(ManifestError::DesktopInvalid {
                        field: "categories",
                        detail: format!("invalid category `{cat}`"),
                    });
                }
            }
            for mt in &desktop.mime_types {
                if mt.is_empty() || mt.contains(';') || mt.chars().any(|c| c.is_control()) {
                    return Err(ManifestError::DesktopInvalid {
                        field: "mime_types",
                        detail: format!("invalid mime type `{mt}`"),
                    });
                }
            }
        }
        desktop::validate(self)?;
        objects::validate(self)?;
        widgets::validate(&self.id, &self.widgets, &self.objects, self.mcp.as_ref())?;
        effects::validate(self)?;
        Ok(())
    }

    /// Resolve effective argument values for an operation call.
    pub fn resolve_operation_call(
        &self,
        op_name: &str,
        supplied: &BTreeMap<String, serde_json::Value>,
        paths: &super::args::PathContext,
    ) -> Result<EffectiveCall, ManifestError> {
        let operation = self
            .operations
            .get(op_name)
            .ok_or_else(|| ManifestError::NeedInvalid {
                op: op_name.to_string(),
                idx: 0,
                detail: "unknown operation".to_string(),
            })?;
        let (values, defaulted) = resolve_effective_args(&operation.args, supplied, Some(paths))
            .map_err(|detail| ManifestError::NeedInvalid {
                op: op_name.to_string(),
                idx: 0,
                detail,
            })?;
        Ok(EffectiveCall { values, defaulted })
    }

    pub fn resolve_mcp_tool_call(
        &self,
        tool_name: &str,
        supplied: &BTreeMap<String, serde_json::Value>,
        paths: &super::args::PathContext,
    ) -> Result<EffectiveCall, ManifestError> {
        let tool = self
            .mcp
            .as_ref()
            .and_then(|service| service.tools.iter().find(|tool| tool.name == tool_name))
            .ok_or_else(|| ManifestError::McpNeedInvalid {
                tool: tool_name.to_string(),
                idx: 0,
                detail: "unknown mcp tool".to_string(),
            })?;
        let (values, defaulted) = resolve_effective_args(&tool.args, supplied, Some(paths))
            .map_err(|detail| ManifestError::McpNeedInvalid {
                tool: tool_name.to_string(),
                idx: 0,
                detail,
            })?;
        Ok(EffectiveCall { values, defaulted })
    }

    /// Validate an MCP tool call and apply every literal manifest default.
    pub fn resolve_mcp_tool_args(
        &self,
        tool_name: &str,
        args: &BTreeMap<String, serde_json::Value>,
    ) -> Result<BTreeMap<String, serde_json::Value>, ManifestError> {
        let service = self
            .mcp
            .as_ref()
            .ok_or_else(|| ManifestError::McpNeedInvalid {
                tool: tool_name.to_string(),
                idx: 0,
                detail: "manifest has no `mcp` block".to_string(),
            })?;
        let tool = service
            .tools
            .iter()
            .find(|tool| tool.name == tool_name)
            .ok_or_else(|| ManifestError::McpNeedInvalid {
                tool: tool_name.to_string(),
                idx: 0,
                detail: "unknown mcp tool".to_string(),
            })?;
        let (resolved, _) = resolve_effective_args(&tool.args, args, None).map_err(|detail| {
            ManifestError::McpNeedInvalid {
                tool: tool_name.to_string(),
                idx: 0,
                detail,
            }
        })?;
        Ok(resolved)
    }
}

fn validate_condition(
    condition: &NeedCondition,
    args: &BTreeMap<&str, &Arg>,
) -> Result<(), String> {
    let (arg_name, expected) = match condition {
        NeedCondition::ArgPresent { arg } => (arg, None),
        NeedCondition::ArgEquals { arg, value } | NeedCondition::ArgNotEquals { arg, value } => {
            (arg, Some(value))
        }
    };
    let declaration = args
        .get(arg_name.as_str())
        .ok_or_else(|| format!("condition references undeclared arg `{arg_name}`"))?;
    if let Some(value) = expected {
        if declaration.repeatable {
            return Err(format!(
                "arg-equals cannot target repeatable arg `{arg_name}`"
            ));
        }
        if value.is_null() || !declaration.accepts_scalar(value) {
            return Err(format!(
                "condition value for `{arg_name}` does not match arg kind `{:?}`",
                declaration.kind
            ));
        }
    }
    Ok(())
}

fn validate_required_when(
    declaration: &Arg,
    condition: &NeedCondition,
    index: usize,
    declarations: &[Arg],
    args: &BTreeMap<&str, &Arg>,
) -> Result<(), String> {
    if declaration.required {
        return Err("required_when cannot be combined with required=true".to_string());
    }
    if declaration.default.is_some() || declaration.repeatable {
        return Err("required_when arguments cannot be repeatable or declare defaults".into());
    }
    let referenced = match condition {
        NeedCondition::ArgPresent { arg }
        | NeedCondition::ArgEquals { arg, .. }
        | NeedCondition::ArgNotEquals { arg, .. } => arg,
    };
    if referenced == &declaration.name {
        return Err("required_when cannot reference its own argument".to_string());
    }
    let referenced_index = declarations
        .iter()
        .position(|candidate| candidate.name == *referenced)
        .ok_or_else(|| format!("required_when references undeclared arg `{referenced}`"))?;
    if referenced_index >= index {
        return Err("required_when must reference an earlier argument".to_string());
    }
    validate_condition(condition, args)
}

pub(crate) fn condition_applies(
    condition: Option<&NeedCondition>,
    args: &BTreeMap<String, serde_json::Value>,
) -> bool {
    match condition {
        None => true,
        Some(NeedCondition::ArgPresent { arg }) => args
            .get(arg)
            .is_some_and(|value| value.as_array().is_none_or(|values| !values.is_empty())),
        Some(NeedCondition::ArgEquals { arg, value }) => args.get(arg) == Some(value),
        Some(NeedCondition::ArgNotEquals { arg, value }) => {
            args.get(arg).is_some_and(|actual| actual != value)
        }
    }
}

fn is_valid_mcp_tool_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_lowercase() => {}
        _ => return false,
    }
    bytes.all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-' || b == b'.'
    })
}

pub(crate) fn canonical_url_and_scope(raw: &str) -> Option<(String, Scope)> {
    let normalized;
    let raw = if raw.contains("://") {
        raw
    } else {
        normalized = format!("https://{raw}");
        &normalized
    };
    let explicit_port = explicit_url_port(raw);
    let parsed = url::Url::parse(raw).ok()?;
    let host = parsed.host()?;
    let rendered = match host {
        url::Host::Domain(host) => host.to_string(),
        url::Host::Ipv4(host) => host.to_string(),
        url::Host::Ipv6(host) => format!("[{host}]"),
    };
    let port = match explicit_port.or_else(|| parsed.port()) {
        Some(port) => port,
        None => match parsed.scheme() {
            "http" => 80,
            "https" => 443,
            _ => return None,
        },
    };
    let mut canonical = parsed.to_string();
    if !matches!(parsed.scheme(), "http" | "https")
        && explicit_port.is_some()
        && parsed.port().is_none()
    {
        let authority_start = canonical.find("://")? + 3;
        let authority_end = canonical[authority_start..]
            .find(['/', '?', '#'])
            .map(|offset| authority_start + offset)
            .unwrap_or(canonical.len());
        canonical.insert_str(authority_end, &format!(":{port}"));
    }
    Some((canonical, Scope::host(format!("{rendered}:{port}"))))
}

fn explicit_url_port(raw: &str) -> Option<u16> {
    let authority = raw
        .split_once("://")?
        .1
        .split(['/', '?', '#'])
        .next()?
        .rsplit('@')
        .next()?;
    let port = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split_once(']')?.1.strip_prefix(':')?
    } else {
        authority.rsplit_once(':')?.1
    };
    port.parse().ok()
}

fn is_valid_id(s: &str) -> bool {
    let mut bytes = s.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_lowercase() => {}
        _ => return false,
    }
    bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Operation keys allow the same alphabet as ids plus `.` so
/// namespaced operations like `notes.create` are legal. They must
/// not be empty, must start with a lowercase letter, and must not
/// contain `..` (which would be a path-traversal vector if a key is
/// ever joined onto a filesystem path).
fn is_valid_operation_key(s: &str) -> bool {
    let mut bytes = s.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_lowercase() => {}
        _ => return false,
    }
    if s.contains("..") {
        return false;
    }
    bytes.all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.' || b == b'-'
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/caps/manifest.rs"
    ));
}
