//! Trusted App / MCP session authority.
//!
//! Every App session in the routed capability registry is root-owned
//! state that privileged providers later trust (see
//! `packages::authorize_package_session` and friends). This module is
//! the only place those rows are minted for an unprivileged caller, so
//! nothing here may treat a request field as authority:
//!
//! * identity (`session_id`, `group`, `app_id`, `role`, `tier`) is
//!   generated here, never copied out of the request;
//! * capabilities are derived from the *installed* manifest plus the
//!   schema-validated arguments the App will actually receive;
//! * the ceiling is the launcher's authenticated authority — either a
//!   trusted parent row resolved from the peer's process ancestry, or,
//!   when the peer belongs to no registered session, the daemon's own
//!   unprivileged home-bounded policy. Isolated extension Hosts instead
//!   use the task/service binding authenticated by the root controller;
//! * `parent_caps` supplied by the caller may only *narrow* that
//!   ceiling, never widen it;
//! * anything above the ceiling needs an approved permission grant,
//!   which only the privileged approval helper can create.
//!
//! A launch that needs consent files one pending request per missing
//! capability, consumes nothing, and returns their ids so the same
//! launcher process can wait for the decisions and retry over its own
//! authenticated connection. Grants are only ever settled as a complete
//! set, so a launch never burns part of an approval.
//!
//! Registration returns an opaque grant handle. It references a grant
//! the capability authority holds, bound to the connecting launcher
//! process (uid, pid, start time, cgroup), short-lived for the bind
//! step, and never handed to the launched App — so an App cannot bind,
//! re-scope, or drop sessions, and an unrelated local process cannot
//! drive somebody else's launch. Binding derives the narrower session
//! grant the App itself runs under; see
//! [`crate::yuosd::authority`].
//!
//! Private Host admission verifies its isolated execution identity and
//! purpose before using the same registration policy below. An arbitrary
//! NoNewPrivs process does not receive a launcher exception.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};

use crate::apps::App;
use crate::caps::{Cap, CapSet, Need, Role, Scope, ScopeBinding, ScopeKind, Verb};
#[cfg(test)]
use crate::caps::Manifest;
use crate::yuosd::protocol::{BrokerError, BrokerErrorKind};
use crate::proc::SessionInfo;
use crate::provenance::Ceiling;

use super::authority;
use super::client_identity::ClientIdentity;
use super::routes::{Access, Command, Route, RouteCall};
use super::state::DaemonState;

#[cfg(target_os = "linux")]
pub(crate) mod gui;

/// The live, bound App instance behind an authenticated App session.
fn live_app_instance(
    decision: &authority::Decision,
    app_id: &str,
) -> Result<crate::provenance::runtime::Instance, String> {
    use crate::provenance::runtime::{self, InstanceClass};

    let refused = || "The caller is not a live authenticated App session".to_string();
    let session = decision.session()?;
    if session.app_id.as_deref() != Some(app_id)
        || decision.session_id() != Some(session.session_id.as_str())
        || session.pending_bind
        || session.ended_at.is_some()
    {
        return Err(refused());
    }
    let owner = decision.owner_uid();
    let trust = crate::provenance::trust_store();
    runtime::assert_live_instance(owner, &session.session_id, &trust)?;
    let instance = runtime::instance_for(owner, &session.session_id)?.ok_or_else(refused)?;
    let process = instance.process.as_ref().ok_or_else(refused)?;
    if instance.class != InstanceClass::App
        || process.uid != owner
        || process.pid != session.pid
        || process.start_time_ticks.is_none()
        || process.start_time_ticks != session.start_time_ticks
        || process.start_time_ticks != crate::proc::read_start_time_ticks_pub(process.pid)
    {
        return Err(refused());
    }
    Ok(instance)
}

pub(crate) fn verify_vendor_app(
    package: &crate::provenance::VerifiedPackage,
    trust: &crate::provenance::trust::TrustStore,
) -> Result<(), String> {
    use crate::provenance::{
        envelope::ENVELOPE_FILE, fsec, trust::VENDOR_TRUST_ROOT, TrustSource, TrustTier,
    };
    use std::path::Path;

    let publisher = Path::new(VENDOR_TRUST_ROOT).join("yuos-app.json");
    if package.dir() != Path::new("/usr/lib/yuos/apps").join(package.id())
        || package.tier() != TrustTier::Vendor
        || !matches!(package.source(), TrustSource::Publisher { key_id }
            if trust.key(key_id).is_some_and(|key| key.source == publisher))
    {
        return Err("This service requires its installed vendor-signed App".into());
    }
    fsec::require_secure_location(package.dir(), &[0]).map_err(|error| error.to_string())?;
    for path in package.files().map(|file| file.path.as_str()).chain([ENVELOPE_FILE]) {
        let node = fsec::lstat(&package.dir().join(path)).map_err(|error| error.to_string())?;
        if node.uid != 0 || node.is_symlink || node.is_group_or_world_writable() {
            return Err("Installed vendor App contains an unprotected resource".into());
        }
    }
    package.assert_current(trust).map_err(|error| error.to_string())
}

/// How long an issued handle may be used to bind a child process.
/// Long enough for a slow interpreter start, short enough that a
/// forgotten handle is not standing authority.
const BIND_WINDOW: Duration = Duration::from_secs(120);

/// How long a launch grant may live. It outlives the bind window
/// because the same handle is what re-scopes an MCP session and
/// deregisters it, but it is still bounded: a launcher that never tears
/// its session down loses the grant, and the App loses the session
/// grant derived from it, at this deadline.
const LAUNCH_GRANT_TTL: Duration = Duration::from_secs(366 * 24 * 60 * 60);

/// How long a bound App session's own grant may live.
///
/// Strictly shorter than the launch grant it is derived from: an
/// attenuation may never extend an expiry, and leaving headroom keeps
/// a bind that happens seconds after registration from being refused
/// for asking for exactly as long as its parent has left.
pub(crate) const SESSION_GRANT_TTL: Duration = Duration::from_secs(365 * 24 * 60 * 60);
const TARGET_CALL_GRANT_TTL: Duration = Duration::from_secs(2 * 60);

/// What the launcher asked to run. The kind decides which part of the
/// manifest the capability derivation reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchKind {
    Operation,
    Gui,
    Mcp,
}

impl LaunchKind {
    fn as_str(self) -> &'static str {
        match self {
            LaunchKind::Operation => "operation",
            LaunchKind::Gui => "gui",
            LaunchKind::Mcp => "mcp",
        }
    }
}

/// Authenticated authority of the process on the other end of the
/// socket. Resolved by `yuosd`, never described by the caller.
#[derive(Debug)]
struct LauncherAuthority {
    pid: u32,
    start_time_ticks: Option<u64>,
    parent: Option<String>,
    direct_owner: bool,
    caps: CapSet,
    tier: Option<u8>,
    scope: Option<String>,
    priority: Option<String>,
    role: Option<String>,
    activity: Option<Arc<crate::caps::activity_boundary::ActivityBoundary>>,
    task_session: Option<Arc<SessionInfo>>,
    workspace: Option<crate::workspaces::boundary::WorkspaceBinding>,
}

/// Everything the capability derivation is allowed to consult.
///
/// `ceiling` is the authenticated launcher authority, already narrowed
/// by any parent capabilities the caller reported. `grant_session` is
/// the identity an approved permission grant must be bound to. It is
/// the authenticated parent session when the daemon resolved one, and
/// otherwise a value derived purely from the peer's own uid, pid and
/// process start time — never anything the request supplied, and never
/// anything a sibling process shares, so one local process can never
/// present itself as another's launch context.
#[derive(Debug)]
struct Delegation {
    uid: u32,
    grant_session: String,
    requester: String,
    ceiling: CapSet,
    /// Where this launcher's relative and `~` path arguments resolve.
    /// Taken from the kernel's view of the peer — its passwd home and
    /// `/proc/<pid>/cwd` — so the scope derived for a path argument
    /// names the resource the App will actually touch.
    paths: crate::caps::args::PathContext,
    activity: Option<Arc<crate::caps::activity_boundary::ActivityBoundary>>,
    workspace: Option<crate::workspaces::boundary::WorkspaceBinding>,
}

impl Delegation {
    fn new(
        launcher: &LauncherAuthority,
        uid: u32,
        home: &std::path::Path,
        params: &Value,
    ) -> Result<Self, String> {
        let grant_session = match &launcher.parent {
            Some(parent) => parent.clone(),
            None => unregistered_grant_identity(uid, launcher.pid, launcher.start_time_ticks)?,
        };
        Ok(Self {
            uid,
            grant_session,
            requester: requester_identity(uid, launcher.pid, launcher.start_time_ticks),
            ceiling: attenuated_ceiling(launcher, params)?,
            paths: crate::caps::args::PathContext {
                home: home.to_path_buf(),
                cwd: process_cwd(launcher.pid),
            },
            activity: launcher.activity.clone(),
            workspace: launcher.workspace.clone(),
        })
    }

    fn configured_model_cap(
        &self,
        verb: Verb,
        config: &OnceLock<Arc<crate::config::YuConfig>>,
    ) -> Result<Cap, BrokerError> {
        crate::paths::RoutedPathContext::for_owner(self.uid, self.paths.home.clone()).scope_sync(|| {
            let config = config.get_or_init(crate::config::load_user_config);
            let model = crate::ai::consent::configured_target(verb, config)
                .map_err(BrokerError::execution)?
                .ok_or_else(|| BrokerError::unavailable(format!(
                    "No usable model is configured for {verb}. Configure that model in Yu OS Agent settings."
                )))?;
            Ok(Cap::new(verb, model.scope()))
        })
    }
}

#[cfg(target_os = "linux")]
fn process_cwd(pid: u32) -> Option<std::path::PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(not(target_os = "linux"))]
fn process_cwd(_pid: u32) -> Option<std::path::PathBuf> {
    None
}

/// One launch's complete capability set, split by what the launcher can
/// already delegate.
///
/// The plan is built in full before anything is authorised, so a launch
/// that needs several approvals asks for all of them at once and either
/// gets all of them or none.
#[derive(Debug, Default)]
struct LaunchPlan {
    caps: CapSet,
    missing: Vec<Cap>,
    app_name: Option<String>,
}

impl LaunchPlan {
    fn require(&mut self, cap: Cap, delegation: &Delegation) {
        if !delegation.ceiling.covers(&cap) && !self.missing.contains(&cap) {
            self.missing.push(cap.clone());
        }
        self.caps.insert(cap);
    }

    fn inherit(&mut self, caps: impl IntoIterator<Item = Cap>) {
        self.caps.extend(caps);
    }
}

fn required_package_ref(params: &Value) -> Result<crate::provenance::runtime::PackageRef, String> {
    let value = params
        .get("package")
        .cloned()
        .ok_or_else(|| "App session omitted its verified package".to_string())?;
    serde_json::from_value(value).map_err(|error| format!("invalid App package identity: {error}"))
}

fn require_expected_package(
    app: &App,
    expected: &crate::provenance::runtime::PackageRef,
) -> Result<Arc<crate::provenance::VerifiedPackage>, String> {
    let package = Arc::clone(app.require_verified()?);
    if !crate::provenance::runtime::PackageRef::of(&package).same_identity(expected) {
        return Err(format!(
            "App `{}` package changed before session authorization",
            app.manifest.id
        ));
    }
    Ok(package)
}

#[cfg(target_os = "linux")]
fn validate_system_desktop_request(
    params: &Value,
    app_id: &str,
    kind: LaunchKind,
    gui_entry: Option<&str>,
) -> Result<(), String> {
    if app_id != yuos_display_registry::SHELL_APP
        || kind != LaunchKind::Gui
        || gui_entry.is_some()
        || params.get("package").is_some()
        || required_string(params, "operation")? != "--gui"
        || !string_array(params, "args")?.is_empty()
    {
        return Err("invalid system desktop launch request".into());
    }
    Ok(())
}

async fn remove_session_row(owner: u32, home: std::path::PathBuf, session_id: &str) {
    let remove_id = session_id.to_string();
    crate::paths::with_user_override(owner, home, async move {
        crate::proc::deregister_session(&remove_id);
    })
    .await;
}

/// Identity an approval grant is bound to when the launcher belongs to
/// no registered session.
///
/// Derived only from kernel-reported facts about this exact peer: its
/// uid, pid and process start time. Deliberately *not* a login session
/// or any other value shared with sibling processes — a sibling can
/// read another launcher's pending request but can never make the
/// daemon derive that launcher's identity for its own connection, so it
/// cannot consume an approval granted to someone else. A denied
/// launcher therefore stays alive, waits for the decision, and retries
/// over the same connection; nothing is carried between processes.
fn unregistered_grant_identity(
    uid: u32,
    pid: u32,
    start_time_ticks: Option<u64>,
) -> Result<String, String> {
    let ticks = start_time_ticks.ok_or_else(|| {
        format!("cannot establish a launch identity for process {pid} without its start time")
    })?;
    Ok(format!("app-launch:uid={uid}:pid={pid}:start={ticks}"))
}

/// Requester label recorded on an approval request so the approval UI
/// and audit trail can tell two launchers of the same user apart. It
/// carries authenticated facts only and is never used for matching, so
/// it is not a reusable secret.
fn requester_identity(uid: u32, pid: u32, start_time_ticks: Option<u64>) -> String {
    match start_time_ticks {
        Some(ticks) => format!("uid:{uid} pid:{pid} start:{ticks}"),
        None => format!("uid:{uid} pid:{pid}"),
    }
}

/// Routes this authority owns.
///
/// Each one is a row in [`crate::yuosd::routes`] pointing straight at
/// the function below it, so there is no second dispatcher here that
/// could drift from the registry's access class, budget or typed
/// decode.
pub const COMMANDS: &[&str] = &[
    "app_session.register",
    "app_session.register_native",
    "mcp_session.register",
    "app_session.bind",
    "app_session.set_transient",
    "app_session.deregister",
    "app_session.relay",
];

pub async fn register(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    let app_id = required_string(&params, "app_id")?;
    let kind = launch_kind(&params)?;
    let gui_entry = params
        .get("gui_entry")
        .map(|_| required_string(&params, "gui_entry"))
        .transpose()?;
    if gui_entry.is_some() && kind != LaunchKind::Gui {
        return Err(BrokerError::execution("GUI entry selection requires a GUI registration"));
    }
    let launcher = authenticate_launcher(client, uid, home.clone()).await?;
    match kind {
        LaunchKind::Mcp => {
            let service_host = client.extension_host.as_ref().is_some_and(|host| {
                host.purpose == crate::extension_host::protocol::HostPurpose::AppService
                    && host.owner_uid == uid
                    && client.execution_uid == Some(host.extension_uid)
                    && client.pid == Some(host.host_pid)
                    && client.start_time_ticks == host.host_start_time_ticks
                    && launcher.start_time_ticks == host.host_start_time_ticks
                    && launcher.parent.is_some()
                    && launcher.parent == host.host_session_id
            });
            if !service_host {
                return Err(BrokerError::authorization(
                    "MCP session registration requires its private App service host",
                ));
            }
        }
        LaunchKind::Operation | LaunchKind::Gui => require_owner_app_launcher(client, &launcher)?,
    }
    let _admission =
        super::app_mutation::admit_for_owner(&app_id, uid).map_err(BrokerError::unavailable)?;
    let delegation = Delegation::new(&launcher, uid, &home, &params)?;
    #[cfg(target_os = "linux")]
    let system_desktop = params.get("system_desktop") == Some(&Value::Bool(true));
    #[cfg(not(target_os = "linux"))]
    let system_desktop = false;
    #[cfg(target_os = "linux")]
    let app = if system_desktop {
        validate_system_desktop_request(&params, &app_id, kind, gui_entry.as_deref())
            .map_err(BrokerError::authorization)?;
        if !gui::system_launcher(client, &launcher).map_err(BrokerError::authorization)? {
            return Err(BrokerError::authorization("system desktop launch requires the authenticated display supervisor"));
        }
        installed_system_desktop().map_err(BrokerError::authorization)?
    } else {
        installed_app(&app_id)?
    };
    #[cfg(not(target_os = "linux"))]
    let app = installed_app(&app_id)?;
    let package = if system_desktop {
        Arc::clone(app.require_verified()?)
    } else {
        require_expected_package(&app, &required_package_ref(&params)?)?
    };
    super::trust_withdrawal::check_package(uid, &package).map_err(BrokerError::authorization)?;
    let package_ref = crate::provenance::runtime::PackageRef::of(&package);
    // Resolved before any plan is built: the ceiling decides whether
    // this launch kind is available at all, and every capability and
    // audience below is filtered through it.
    let ceiling = app_ceiling(&app)?;
    if matches!(kind, LaunchKind::Mcp) && !ceiling.allows_mcp_attach() {
        return Err(format!(
            "App `{app_id}` is {}-trusted and may not run as an MCP server; \
             sign and install it to attach a session",
            ceiling.label()
        )
        .into());
    }
    #[cfg(target_os = "linux")]
    let gui_draft = if kind == LaunchKind::Gui {
        super::gui::Manager::get().map_err(BrokerError::unavailable)?;
        if !string_array(&params, "args")?.is_empty() {
            return Err(BrokerError::execution(
                "GUI user arguments belong in app.gui.launch",
            ));
        }
        Some(
            gui::Draft::new(
                package.clone(),
                gui_entry.as_deref(),
                &required_string(&params, "operation")?,
                client,
                &launcher,
                &delegation,
            )
            .map_err(BrokerError::unavailable)?,
        )
    } else {
        None
    };
    #[cfg(not(target_os = "linux"))]
    if kind == LaunchKind::Gui {
        return Err(BrokerError::unavailable(
            "authenticated GUI launch requires Linux",
        ));
    }
    #[cfg(target_os = "linux")]
    let desktop_shell = gui_draft.as_ref().is_some_and(|draft| draft.desktop_shell);
    #[cfg(not(target_os = "linux"))]
    let desktop_shell = false;
    #[cfg(target_os = "linux")]
    let owner_settings = gui_draft.as_ref().is_some_and(|draft| draft.owner_settings);
    #[cfg(not(target_os = "linux"))]
    let owner_settings = false;
    let preinstalled = super::preinstalled::approved(&package);
    let official_vendor = !system_desktop
        && (preinstalled
            || verify_vendor_app(&package, &crate::provenance::trust_store()).is_ok());
    let explicit_gui = kind == LaunchKind::Gui && !app.manifest.gui_entry(gui_entry.as_deref())?.legacy_needs;
    let defaults = if !desktop_shell && preinstalled && launcher.parent.is_none() && client.extension_host.is_none()
        && (explicit_gui || kind != LaunchKind::Gui && (client.attended_local || official_vendor))
    {
        Some(super::preinstalled::Defaults::Preinstalled)
    } else {
        #[cfg(target_os = "linux")]
        {
            if !desktop_shell && explicit_gui && gui_draft.as_ref().is_some_and(|draft| draft.owner_launch) {
                super::preinstalled::official_desktop(uid, &package)
                    .map_err(BrokerError::authorization)?
            } else {
                None
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    };

    let (command, mut plan) = match kind {
        LaunchKind::Operation => {
            let operation = required_string(&params, "operation")?;
            let args = string_array(&params, "args")?;
            let plan = operation_plan(&app, &operation, &args, &delegation, &ceiling)?;
            (format!("yu app {app_id} {operation}"), plan)
        }
        LaunchKind::Gui => {
            let exec = required_string(&params, "operation")?;
            let selected = app.manifest.gui_entry(gui_entry.as_deref())?;
            let command = selected.cli_selector();
            let plan = gui_plan(&app, gui_entry.as_deref(), &exec, &delegation, &ceiling)?;
            (format!("yu app {app_id} {command}"), plan)
        }
        LaunchKind::Mcp => {
            let tool = required_string(&params, "tool")?;
            app.manifest
                .mcp
                .as_ref()
                .and_then(|service| service.tools.iter().find(|declared| declared.name == tool))
                .ok_or_else(|| format!("App `{app_id}` has no MCP tool `{tool}`"))?;
            crate::agent::tools::app_gateway::invoke_target(&app_id, &tool)?;
            (format!("yu app {app_id} mcp {tool}"), LaunchPlan::default())
        }
    };
    plan.app_name = Some(app.manifest.name.current().trim().to_owned());
    #[cfg(target_os = "linux")]
    if desktop_shell {
        if !gui::desktop_shell_startup_caps().covers_all(&plan.caps) {
            return Err(BrokerError::authorization(
                "desktop shell requests capabilities outside the OS startup policy",
            ));
        }
        for cap in gui::desktop_shell_startup_caps().iter() {
            plan.caps.insert(cap.clone());
        }
        plan.missing.clear();
    }
    if !desktop_shell && !preinstalled && !official_vendor {
        super::system_review::require_app_review(uid, &app, &delegation.requester)?;
    }
    let policy = crate::approvals::app_policy::InstalledPolicy::from_app(uid, &app, &home)
        .map_err(BrokerError::authorization)?;
    policy.require(&plan.caps).map_err(BrokerError::authorization)?;
    #[cfg(target_os = "linux")]
    let apply_saved = gui_draft.as_ref().is_some_and(|draft| draft.owner_launch);
    #[cfg(not(target_os = "linux"))]
    let apply_saved = false;
    plan.missing.retain(|cap| {
        !(official_vendor
            || apply_saved && policy.allows(cap)
            || defaults.as_ref().is_some_and(|defaults| defaults.allows(cap, &home)))
    });
    let mut caps = if !app.manifest.permissions.is_empty() {
        authorize_coarse_app_permissions(
            uid,
            &app,
            &home,
            &delegation,
            &ceiling,
            official_vendor || desktop_shell || owner_settings,
        )?
    } else {
        authorize_plan(&delegation, plan, &ceiling, &app_id)?
    };
    if official_vendor || desktop_shell || owner_settings {
        for &verb in crate::caps::ALL_VERBS {
            caps.insert(Cap::new(verb, Scope::Wild));
        }
    }
    let optional_gui = if kind == LaunchKind::Gui {
        authorize_optional_gui_needs(
            &app, gui_entry.as_deref(), &delegation, &ceiling, &mut caps, desktop_shell,
            owner_settings || (official_vendor && launcher.parent.is_none()),
            defaults.as_ref(), apply_saved, &policy,
        )
    } else {
        OptionalGuiAuthorization::default()
    };
    let session_id = format!("app-{}", uuid::Uuid::new_v4().simple());
    let info = SessionInfo {
        session_id: session_id.clone(),
        // Bound to the spawned child immediately after launch. App
        // sessions with pid 0 are denied by caps enforcement for the
        // duration of that window.
        pid: 0,
        command: vec![command],
        started_at: chrono::Utc::now().to_rfc3339(),
        stdout_path: String::new(),
        stderr_path: String::new(),
        group: Some(
            if kind == LaunchKind::Mcp {
                "app-mcp"
            } else {
                "app"
            }
            .to_string(),
        ),
        parent: launcher.parent.clone(),
        workdir: Some(app.dir.to_string_lossy().into_owned()),
        exit_code: None,
        ended_at: None,
        tier: Some(worker_floor(launcher.tier)),
        scope: launcher.scope.clone(),
        priority: launcher.priority.clone(),
        caps: Some(caps.clone()),
        transient_caps: None,
        role: launcher.role.clone(),
        app_id: Some(app_id.to_string()),
        pending_bind: true,
        start_time_ticks: None,
        client: crate::session::SessionClient::new(crate::session::SessionSource::App, false, true),
    };

    let proc_dir = install_session(uid, home.clone(), info).await?;
    if let Err(error) = super::trust_withdrawal::check_package(uid, &package) {
        remove_session_row(uid, home, &session_id).await;
        return Err(BrokerError::authorization(error));
    }
    let handle = match issue_launch_grant_with_gui(
        &session_id,
        Some(&app_id),
        uid,
        &launcher,
        &caps,
        Some(&ceiling),
        kind == LaunchKind::Gui,
    ) {
        Ok(handle) => handle,
        Err(error) => {
            remove_session_row(uid, home, &session_id).await;
            return Err(BrokerError::execution(error));
        }
    };
    crate::provenance::runtime::register(uid, &session_id, &package);
    #[cfg(target_os = "linux")]
    let default_event = match (desktop_shell, defaults.as_ref()) {
        (true, _) => Some("desktop.shell_startup"),
        (_, Some(super::preinstalled::Defaults::Preinstalled)) => Some("app.preinstalled_launch"),
        (_, Some(super::preinstalled::Defaults::OfficialDesktop(_))) => Some("app.official_desktop_launch"),
        _ => None,
    };
    #[cfg(target_os = "linux")]
    if let Some(draft) = gui_draft {
        let reserved = draft
            .finish(session_id.clone(), caps.clone(), optional_gui.ungranted.clone(),
                optional_gui.approval_expiry, defaults)
            .and_then(|registration| super::gui::Manager::get()?.reserve(registration));
        if let Err(error) = reserved {
            authority::authority().revoke_session(&session_id);
            remove_session_row(uid, home.clone(), &session_id).await;
            crate::provenance::runtime::deregister(uid, &session_id);
            return Err(BrokerError::unavailable(error));
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(event) = default_event {
        crate::provenance::audit(event, json!({
            "owner_uid": uid,
            "app_id": app_id,
            "content_digest": package.content_digest(),
            "session_id": session_id,
        }));
    }
    let mut response = json!({
        "session_id": session_id,
        "proc_data_dir": proc_dir,
        "app_id": app_id,
        "handle": handle,
        // What yuosd actually granted, so the launcher builds its
        // sandbox from the daemon's decision instead of its own
        // resolution of the same manifest. A launcher that finds a
        // wider set than this refuses to launch.
        "caps": caps,
        "package": package_ref,
        "trust_tier": ceiling.label(),
        "root_custody": kind != LaunchKind::Gui && !client.extension_host.as_ref().is_some_and(|host|
            host.purpose == crate::extension_host::protocol::HostPurpose::AppService),
    });
    #[cfg(target_os = "linux")]
    if kind == LaunchKind::Operation {
        // A declared network need keeps its legacy semantics, even when
        // a conditional need was not selected for this invocation.
        let without_legacy_egress = params["operation"].as_str()
            .and_then(|name| app.manifest.operations.get(name))
            .is_some_and(|operation| !operation.needs.iter().any(|need| need.verb == Verb::NET_DIAL));
        response["owner_public_egress"] = json!(
            without_legacy_egress
                && (launcher.parent.is_some() || client.attended_local)
                && allows_owner_public_egress(client, &launcher, package.envelope_sha256().is_some())
        );
    }
    if kind == LaunchKind::Gui {
        response["optional_needs_ungranted"] = json!(optional_gui.ungranted);
        let data_dir = crate::paths::RoutedPathContext::for_owner(uid, home)
            .scope_sync(crate::paths::user_data_dir);
        response["gui_data_dir"] = serde_json::to_value(data_dir).map_err(|error| {
            BrokerError::execution(format!("encode GUI data location: {error}"))
        })?;
    }
    Ok(response)
}

pub async fn register_native(_params: Value, _client: &ClientIdentity) -> Result<Value, BrokerError> {
    Err(BrokerError::unavailable(
        "Legacy native App registration is retired; use the declared stdin operation through the ordinary App Host",
    ))
}

pub async fn register_mcp(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    let command = required_string(&params, "command")?;
    let launcher = authenticate_launcher(client, uid, home.clone()).await?;
    let caps = attenuated_ceiling(&launcher, &params)?;
    if caps.is_empty() {
        return Err("launcher has no capabilities to delegate to an MCP child".to_string());
    }
    if let Some(activity) = &launcher.activity {
        if !activity.approval_needs(&caps)?.is_empty() {
            return Err(
                "Activity confirmation requires declared per-call App capabilities; \
                 a general MCP launch cannot retain that confirmation as standing authority"
                    .to_string(),
            );
        }
    }
    let session_id = format!("mcp-{}", uuid::Uuid::new_v4().simple());
    let info = SessionInfo {
        session_id: session_id.clone(),
        pid: 0,
        command: vec![command],
        started_at: chrono::Utc::now().to_rfc3339(),
        stdout_path: String::new(),
        stderr_path: String::new(),
        group: Some("mcp".to_string()),
        parent: launcher.parent.clone(),
        workdir: None,
        exit_code: None,
        ended_at: None,
        tier: launcher.tier,
        scope: launcher.scope.clone(),
        priority: launcher.priority.clone(),
        caps: Some(caps.clone()),
        transient_caps: None,
        role: launcher.role.clone(),
        app_id: None,
        pending_bind: true,
        start_time_ticks: None,
        client: crate::session::SessionClient::new(
            crate::session::SessionSource::ExternalMcp,
            false,
            true,
        ),
    };
    let (proc_dir, handle) = install_authorized_session(uid, home, info, &launcher, None).await?;
    Ok(json!({
        "session_id": session_id,
        "proc_data_dir": proc_dir,
        "handle": handle,
    }))
}

pub async fn bind(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    let session_id = required_string(&params, "session_id")?;
    if is_gui_session(&session_id)? {
        return Err("GUI processes are created and bound only by Root GUI custody".to_string());
    }
    let handle = required_string(&params, "handle")?;
    let launcher_pid = client
        .pid
        .ok_or_else(|| "yuosd peer pid is unavailable".to_string())?;
    // The route middleware already resolved this handle to a live
    // grant bound to this exact launcher process; what is left is the
    // route's own contract — the handle covers this session, it is
    // still inside the bind window, and the process being bound really
    // is the launcher's child.
    let launch = require_launch_grant(client, &handle, &session_id, uid)?;
    let _admission = launch.subject.app_id.as_deref()
        .map(|app| super::app_mutation::admit_for_owner(app, uid)).transpose()?;
    if let Some(binding) = &launch.subject.activity {
        binding.check()?;
    }
    if launch.issued_ago > BIND_WINDOW {
        return Err("App launch handle expired before binding a process".to_string());
    }
    let child_pid = required_u32(&params, "pid")?;
    if child_pid == launcher_pid {
        return Err("App session must bind a child process".to_string());
    }
    if !is_descendant_of(child_pid, launcher_pid) {
        return Err(format!(
            "process {child_pid} is not descended from launcher {launcher_pid}"
        ));
    }
    let execution_uid = client.execution_uid.unwrap_or(uid);
    if process_uid(child_pid) != Some(execution_uid) {
        return Err(format!(
            "App process {child_pid} is not owned by execution uid {execution_uid}"
        ));
    }
    // Re-resolved from the installed package rather than remembered
    // from `register`, so a revocation landing between the two is seen
    // here and the session grant is never derived from a stale tier.
    let ceiling = match launch.subject.app_id.as_deref() {
        Some(app_id) => Some(installed_app_for_session(uid, &session_id, app_id)?.1),
        None => None,
    };
    #[cfg(target_os = "linux")]
    if let Some(app_id) = launch.subject.app_id.as_deref() {
        let service_owned = client.extension_host.as_ref().is_some_and(|host|
            host.purpose == crate::extension_host::protocol::HostPurpose::AppService);
        if !service_owned {
            let socket = required_string(&params, "custody_socket")?;
            super::app_execution::bind(&session_id, app_id, child_pid, std::path::Path::new(&socket), &handle, client).await?;
        }
    }
    let bind_id = session_id.clone();
    let bound_caps = crate::paths::with_user_override(uid, home, async move {
        crate::proc::bind_session_process(&bind_id, child_pid)?;
        crate::proc::session_info_by_id(&bind_id)
            .and_then(|session| session.caps)
            .ok_or_else(|| "App session lost its capabilities during bind".to_string())
    })
    .await?;
    // The registry row was written by `register` under this same
    // ceiling, but it is re-clamped before it becomes live authority:
    // the row is a file, and a grant derived from a file nobody
    // re-checked is a grant derived from whatever last wrote it.
    let bound_caps = match ceiling.as_ref() {
        Some(ceiling) => clamp_to_ceiling(
            ceiling,
            launch.subject.app_id.as_deref().unwrap_or_default(),
            &bound_caps,
            "bind",
        ),
        None => bound_caps,
    };
    if let Some(app_id) = launch.subject.app_id.as_deref() {
        installed_app_for_session(uid, &session_id, app_id)?;
    }
    // Deriving the session grant is what makes `bind` one-shot: the
    // store refuses a second claim on a session index, so two
    // concurrent binds cannot both install one.
    issue_session_grant(
        &handle,
        &session_id,
        launch.subject.app_id.as_deref(),
        uid,
        child_pid,
        &bound_caps,
        ceiling.as_ref(),
    )?;
    if launch.subject.app_id.is_some() {
        crate::provenance::runtime::bind_process(uid, &session_id, child_pid);
    }
    // The worker runs inside a mount and pid namespace and cannot
    // present its own session grant: the only process outside it that
    // legitimately speaks for the session is the launcher that built
    // the sandbox. It gets a relay grant — no capabilities of its own,
    // bound `Process`-tight to this launcher, naming this one session —
    // and the worker never sees it.
    //
    // Developer-trusted content is refused one outright rather than
    // handed an empty one: an unminted handle leaves the launcher's
    // relay slot empty, and `worker::broker::relay` fails closed on an
    // empty slot, so no privileged route is even addressable.
    let relay_handle = match ceiling.as_ref() {
        Some(ceiling) if !ceiling.allows_relay() => {
            crate::provenance::audit(
                "provenance.relay_refused",
                json!({
                    "package_kind": "app",
                    "package_id": launch.subject.app_id.as_deref().unwrap_or_default(),
                    "trust_tier": ceiling.label(),
                    "session_id": session_id,
                }),
            );
            Value::Null
        }
        _ => Value::String(issue_relay_grant(
            &handle,
            &session_id,
            launch.subject.app_id.as_deref(),
            uid,
            launcher_pid,
        )?),
    };
    Ok(json!({"bound": true, "relay_handle": relay_handle}))
}

/// Serializer for one App session's capability transitions.
///
/// The registry swap and the grant re-derivation are two separate
/// critical sections — one over the routed registry file, one over the
/// authority store — and nothing in either makes them one. Two calls
/// left to interleave produce exactly the mismatch this path exists to
/// prevent:
///
/// ```text
///   A: swap(x)                              registry = x
///   B:          swap(y)                     registry = y
///   B:          reissue(y)                  authority = y
///   A: reissue(x)                           authority = x   <-- registry says y
/// ```
///
/// and a teardown landing in the same window leaves a live grant for a
/// row that no longer exists. So every transition for a given session —
/// re-scope, clear and deregistration alike — takes this lock first and
/// holds it across both halves, including the rollback. It is keyed by
/// session id, so unrelated Apps never wait on each other, and the
/// entry is dropped when the session is deregistered.
fn session_locks() -> &'static Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn session_lock(session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = session_locks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks
        .entry(session_id.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// Forget a session's serializer once nothing is waiting on it.
///
/// Dropping the entry unconditionally would let a caller already
/// blocked on the old mutex run alongside a later caller that got a
/// fresh one. The strong count tells us whether that can happen: two
/// means the map and this caller, and nobody else. Anything higher
/// leaves the entry in place, and the next teardown collects it.
fn release_session_lock(session_id: &str) {
    let mut locks = session_locks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let is_idle = locks
        .get(session_id)
        .map(|lock| Arc::strong_count(lock) <= 2)
        .unwrap_or(false);
    if is_idle {
        locks.remove(session_id);
    }
}

pub(crate) async fn prepare_app_service_call(
    params: Value,
    client: &ClientIdentity,
) -> Result<super::app_services::PreparedAppServiceCall, BrokerError> {
    let extension = client
        .extension_host
        .as_ref()
        .ok_or_else(|| BrokerError::authorization("App service calls require a private task host"))?
        .clone();
    if extension.purpose != crate::extension_host::protocol::HostPurpose::Task
        || extension.owner_uid != client.require_uid()?
        || client.execution_uid != Some(extension.extension_uid)
        || client.pid != Some(extension.host_pid)
        || client.start_time_ticks != extension.host_start_time_ticks
        || crate::proc::read_start_time_ticks_pub(extension.host_pid)
            != extension.host_start_time_ticks
    {
        return Err(BrokerError::authorization(
            "App service call did not come from its live task host",
        ));
    }

    let app_id = required_string(&params, "app_id")?;
    let tool = required_string(&params, "tool")?;
    let arguments = params
        .get("arguments")
        .and_then(Value::as_object)
        .ok_or_else(|| "App service call arguments must be an object".to_string())?;
    let audit: crate::extension_host::protocol::AppInvocationAudit = params
        .get("audit")
        .cloned()
        .ok_or_else(|| "App service call omitted its audit binding".to_string())
        .and_then(|value| {
            serde_json::from_value(value)
                .map_err(|error| format!("invalid App service audit binding: {error}"))
        })?;
    audit.validate_shape()?;
    if audit.app_id != app_id
        || audit.tool != tool
        || audit.capability_generation != extension.capability_generation
        || audit.context.task_id.as_deref() != Some(extension.lease_id.as_str())
        || audit.context.session_id.as_deref() != extension.authority_session_id.as_deref()
    {
        return Err(BrokerError::authorization(
            "App service audit does not match its authenticated task",
        ));
    }

    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    let launcher = authenticate_launcher(client, uid, home.clone()).await?;
    if launcher.parent.as_deref() != extension.host_session_id.as_deref() {
        return Err(BrokerError::authorization(
            "App service call did not come from the authenticated task host session",
        ));
    }
    let delegation = Delegation::new(&launcher, uid, &home, &params)?;
    validate_mcp_call_context(&audit.context, &launcher, &delegation, uid, &home).await?;

    let generation = crate::agent::tools::exposure::capability_generation(&delegation.ceiling);
    if generation != audit.capability_generation {
        return Err(BrokerError::authorization(
            "MCP App caller capabilities changed before daemon authorization",
        ));
    }
    let supplied: BTreeMap<String, Value> = arguments
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    finalize_prepared_app_service_call(
        &installed_app(&app_id)?,
        &tool,
        &supplied,
        &delegation,
        audit.context,
        uid,
        false,
    )
}

/// Derive a fully authorized [`PreparedAppServiceCall`] from an
/// already-authenticated invocation.
///
/// This is the shared tail of both the private-task-host and the local
/// CLI paths: given the verified App, the exact tool and arguments, the
/// authenticated delegation, and a daemon-derived call context, it
/// resolves the manifest tool and applies the ceiling, resource policy and
/// consent to that tool's exact target capabilities.
fn finalize_prepared_app_service_call(
    app: &App,
    tool: &str,
    supplied: &BTreeMap<String, Value>,
    delegation: &Delegation,
    context: crate::agent::tools::app_gateway::McpCallContext,
    uid: u32,
    local_defaults: bool,
) -> Result<super::app_services::PreparedAppServiceCall, BrokerError> {
    let app_id = app.manifest.id.as_str();
    let verified = app.require_verified()?;
    super::trust_withdrawal::check_package(uid, verified)
        .map_err(BrokerError::authorization)?;
    let ceiling = verified.ceiling();
    if !ceiling.allows_mcp_attach() {
        return Err(BrokerError::authorization(
            "App trust tier does not permit MCP services",
        ));
    }
    crate::agent::tools::app_gateway::authorize_manifest(&app.manifest, &context.caller)
        .map_err(BrokerError::authorization)?;
    crate::agent::tools::app_gateway::authorize_app_tool(&app.manifest, tool, &context)
        .map_err(BrokerError::authorization)?;
    crate::agent::tools::app_gateway::invoke_target(app_id, tool)?;
    let generation = crate::agent::tools::exposure::capability_generation(&delegation.ceiling);
    let service = app
        .manifest
        .mcp
        .as_ref()
        .ok_or_else(|| format!("App `{app_id}` does not expose an MCP service"))?;
    let declared_tool = service
        .tools
        .iter()
        .find(|candidate| candidate.name == tool)
        .ok_or_else(|| format!("App `{app_id}` has no mcp tool `{tool}`"))?;
    let effective = app
        .manifest
        .resolve_mcp_tool_call(tool, supplied, &delegation.paths)
        .map_err(|error| format!("resolve `{tool}` capabilities: {error}"))?;
        let official = super::authority::is_official_app_id(app_id);
        let (placement_caps, brokered_file) =
            super::brokered_file::split(&declared_tool.needs, &effective.needs)
                .map_err(BrokerError::authorization)?;
        let placement = if official {
            crate::agent::tools::yu_apps_session::CallPlacement::Reusable
        } else {
            crate::agent::tools::yu_apps_session::classify_call_placement(
                app_id,
                &placement_caps,
                brokered_file.is_some(),
            )
        };
        if let crate::agent::tools::yu_apps_session::CallPlacement::Unsupported(reason) = &placement
        {
            return Err(BrokerError::authorization(format!(
                "App `{app_id}` tool `{tool}` cannot be authorized: {reason}"
            )));
        }
        let authorized_mounts = if official
            || placement == crate::agent::tools::yu_apps_session::CallPlacement::Reusable
        {
            Vec::new()
        } else {
            crate::worker::derive::authorize_granted_path_mounts(&CapSet::from_caps(placement_caps))
                .map_err(BrokerError::authorization)?
        };
    let mut plan = derive_plan(
        &declared_tool.needs,
        &effective.needs,
        delegation,
        &ceiling,
        app_id,
    )?;
    for cap in declared_tool.implicit_path_read_caps(&effective.values) {
        plan.require(cap, delegation);
    }
    // A broad parent write grant is not the protected approval for this
    // apply. Require either an exact live delegation or the ordinary
    // owner approval for the exact path.
    let brokered_write = brokered_file
        .as_ref()
        .filter(|file| file.writable())
        .and_then(|file| file.caps(true).into_iter().find(|cap| cap.verb == Verb::FS_WRITE));
    if let Some(cap) = &brokered_write {
        if !delegation.ceiling.iter().any(|held| held == cap) && !plan.missing.contains(cap) {
            plan.missing.push(cap.clone());
        }
    }
    plan.app_name = Some(app.manifest.name.current().trim().to_owned());
    super::system_review::require_app_review(uid, app, &delegation.requester)?;
    crate::approvals::app_policy::InstalledPolicy::from_app(uid, app, &delegation.paths.home)
        .and_then(|policy| policy.require(&plan.caps)).map_err(BrokerError::authorization)?;
    if local_defaults && super::preinstalled::approved(verified) {
        plan.missing.retain(|cap| {
            Some(cap) == brokered_write.as_ref()
                || !super::preinstalled::allows(cap, &delegation.paths.home)
        });
    }
    let authorized = if !app.manifest.permissions.is_empty() {
        authorize_coarse_app_permissions(
            uid,
            app,
            &delegation.paths.home,
            delegation,
            &ceiling,
            official,
        )?
    } else {
        authorize_plan(delegation, plan, &ceiling, app_id)?
    };
    let activity = delegation
        .activity
        .as_ref()
        .map(|boundary| boundary.binding_for_authorized(&authorized))
        .transpose()
        .map_err(BrokerError::authorization)?;
    let package = crate::provenance::runtime::PackageRef::of(verified);
    let deadline_ms = context
        .deadline_unix_ms
        .ok_or_else(|| "App service call omitted its deadline".to_string())?;
    let mut session_caps = authorized;
    if let Some(file) = &brokered_file {
        let required = file.caps(file.writable());
        if !required.iter().all(|cap| session_caps.iter().any(|held| held == cap))
            || !ceiling.allows_audience(crate::provenance::ceiling::Audience::SystemService)
        {
            return Err(BrokerError::authorization(
                "App ceiling does not allow the exact brokered file",
            ));
        }
        session_caps = CapSet::from_caps(
            session_caps.iter().filter(|cap| !required.contains(cap)).cloned(),
        );
    }
    Ok(super::app_services::PreparedAppServiceCall {
        owner_uid: uid,
        app_id: app_id.to_string(),
        tool: tool.to_string(),
        arguments: Value::Object(effective.values.into_iter().collect()),
        context,
        capability_generation: generation,
        package,
        caps: session_caps,
        brokered_file,
        placement,
        authorized_mounts,
        lifecycle: service.lifecycle,
        deadline_ms,
        activity,
    })
}

/// The daemon-derived workload id for an authenticated local CLI
/// principal.
///
/// Encodes only kernel-reported facts about the exact peer — its uid,
/// pid and process start time — in a form that satisfies the call
/// context's workload-id grammar. It is never anything the request
/// supplied and is never shared with a sibling launcher.
fn cli_principal_id(uid: u32, pid: u32, start_time_ticks: Option<u64>) -> String {
    match start_time_ticks {
        Some(ticks) => format!("cli.uid{uid}.pid{pid}.start{ticks}"),
        None => format!("cli.uid{uid}.pid{pid}"),
    }
}

/// Authenticated local CLI App invocation preparation.
///
/// The request body carries only the exact App id, tool and arguments.
/// Everything with authority — the caller principal, call context,
/// capability ceiling, target capabilities, verified package, owner uid
/// and deadline — is derived here from the peer's [`ClientIdentity`],
/// its process ancestry / registered launcher session, the verified
/// package and the installed manifest. The caller principal is a fresh
/// [`McpPrincipalKind::Cli`] the daemon mints; a private task host can
/// never reach this route, and this route can never mint a task host
/// principal.
pub(crate) async fn prepare_cli_app_service_call(
    params: Value,
    client: &ClientIdentity,
) -> Result<super::app_services::PreparedAppServiceCall, BrokerError> {
    use crate::provenance::runtime::PackageRef;
    use crate::agent::tools::app_gateway::{
        McpCallContext, McpPrincipal, McpPrincipalKind, CALL_CONTEXT_WIRE_VERSION,
    };

    // The CLI principal is derived from the peer itself. A daemon-owned
    // Extension Host (task host or App service host) is not a human CLI
    // process and must never drive this route, so a task host can neither
    // reach it nor forge a CLI identity through it.
    if client.extension_host.is_some() {
        return Err(BrokerError::authorization(
            "App service CLI calls do not come from an Extension Host",
        ));
    }

    let app_id = required_string(&params, "app_id")?;
    let tool = required_string(&params, "tool")?;
    let arguments = params
        .get("arguments")
        .and_then(Value::as_object)
        .ok_or_else(|| "App service CLI call arguments must be an object".to_string())?;

    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    // Identity, ceiling and path context come from the authenticated peer
    // and its process ancestry / registered launcher session. `Value::Null`
    // is passed as the params for ceiling derivation so no caller-supplied
    // `parent_caps` (or any other field) can influence the launcher ceiling.
    let launcher = authenticate_launcher(client, uid, home.clone()).await?;
    require_owner_app_launcher(client, &launcher)?;
    let delegation = Delegation::new(&launcher, uid, &home, &Value::Null)?;

    let now = crate::agentd::grant::now_ms();
    let deadline_ms = now.saturating_add(crate::extension_host::protocol::MAX_REQUEST_TIMEOUT_MS);
    let call_id = format!("cli-{}", uuid::Uuid::new_v4().simple());
    let context = McpCallContext {
        wire_version: CALL_CONTEXT_WIRE_VERSION,
        trace_id: call_id.clone(),
        call_id,
        deadline_unix_ms: Some(deadline_ms),
        session_id: None,
        task_id: None,
        caller: McpPrincipal {
            kind: McpPrincipalKind::Cli,
            id: cli_principal_id(uid, launcher.pid, launcher.start_time_ticks),
            owner_uid: uid,
        },
        assertions: Default::default(),
    };
    context.validate().map_err(BrokerError::authorization)?;

    let app = installed_app(&app_id)?;
    let supplied: BTreeMap<String, Value> = arguments
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    if let Some(expected) = params.get("expected_package") {
        let expected: PackageRef = serde_json::from_value(expected.clone())
            .map_err(|_| BrokerError::authorization("Invalid App UI package binding"))?;
        if PackageRef::of(app.require_verified()?) != expected {
            return Err(BrokerError::authorization(
                "The App package changed; reopen its Web interface before calling it",
            ));
        }
    }
    finalize_prepared_app_service_call(
        &app, &tool, &supplied, &delegation, context, uid,
        launcher.parent.is_none() && client.attended_local,
    )
}

/// Controlled App→App call preparation.
///
/// The caller is the authenticated App session behind `decision`; its
/// identity and manifest come from its live instance and verified package,
/// never from the request. Both sides must declare the exact tool: the
/// caller in `app_calls`, the target in that tool's `app_access`. The
/// target receives only authority derived from its own `needs[]` with an
/// empty ceiling, so nothing is inherited from the caller. A built-in
/// caller (protected vendor package selected by the OS) gets the target's
/// preinstalled defaults; every other caller uses the ordinary approvals.
pub(crate) async fn prepare_app_to_app_call(
    params: Value,
    decision: &authority::Decision,
) -> Result<super::app_services::PreparedAppServiceCall, BrokerError> {
    use crate::agent::tools::app_gateway::{
        McpCallContext, McpPrincipal, McpPrincipalKind, CALL_CONTEXT_WIRE_VERSION,
    };
    use crate::provenance::runtime::PackageRef;

    let caller_id = decision
        .app_id()
        .ok_or_else(|| BrokerError::authorization("App calls require an authenticated App session"))?
        .to_string();
    let uid = decision.owner_uid();
    if uid == 0 {
        return Err(BrokerError::authorization("App calls require a non-root owner"));
    }
    let instance = live_app_instance(decision, &caller_id).map_err(BrokerError::authorization)?;
    let caller = installed_app(&caller_id)?;
    let caller_package = caller.require_verified()?;
    if instance.package.as_ref() != Some(&PackageRef::of(caller_package)) {
        return Err(BrokerError::authorization("The calling App package changed; restart it"));
    }
    super::trust_withdrawal::check_package(uid, caller_package)
        .map_err(BrokerError::authorization)?;

    let app_id = required_string(&params, "app_id")?;
    let tool = required_string(&params, "tool")?;
    if !caller.manifest.declares_app_call(&app_id, &tool) {
        return Err(BrokerError::authorization(format!(
            "App `{caller_id}` did not declare a call to `{app_id}/{tool}`"
        )));
    }
    let arguments = params
        .get("arguments")
        .and_then(Value::as_object)
        .ok_or_else(|| "App call arguments must be an object".to_string())?;
    let assertions = match params.get("assertions") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(value) => serde_json::from_value::<BTreeMap<String, String>>(value.clone())
            .map_err(|_| BrokerError::authorization("App call assertions must be a string map"))?,
    };

    let session = decision.session()?;
    let ticks = session.start_time_ticks;
    let home = crate::paths::verified_home_for_uid(uid).map_err(BrokerError::execution)?;
    let delegation = Delegation {
        uid,
        grant_session: session.session_id.clone(),
        requester: format!("app:{caller_id} {}", requester_identity(uid, session.pid, ticks)),
        ceiling: CapSet::new(),
        paths: crate::caps::args::PathContext { home, cwd: None },
        activity: None,
        workspace: None,
    };
    let now = crate::agentd::grant::now_ms();
    let call_id = format!("app-{}", uuid::Uuid::new_v4().simple());
    let context = McpCallContext {
        wire_version: CALL_CONTEXT_WIRE_VERSION,
        trace_id: call_id.clone(),
        call_id,
        deadline_unix_ms: Some(
            now.saturating_add(crate::extension_host::protocol::MAX_REQUEST_TIMEOUT_MS),
        ),
        session_id: None,
        task_id: None,
        caller: McpPrincipal {
            kind: McpPrincipalKind::App,
            id: caller_id.clone(),
            owner_uid: uid,
        },
        assertions,
    };
    context.validate().map_err(BrokerError::authorization)?;

    let builtin = verify_vendor_app(caller_package, &crate::provenance::trust_store()).is_ok()
        && super::preinstalled::approved(caller_package);
    if !builtin {
        // Third-party callers need the per-user first-call consent
        // (caller + target tool + owner) from the protected OS review,
        // which is not wired yet. Fail closed rather than reuse approvals.
        return Err(BrokerError::authorization(format!(
            "not_authorized: App `{caller_id}` has no consent to call `{app_id}/{tool}`"
        )));
    }
    let target = installed_app(&app_id)?;
    let supplied: BTreeMap<String, Value> = arguments
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let prepared =
        finalize_prepared_app_service_call(&target, &tool, &supplied, &delegation, context, uid, true)?;
    decision.ensure_current().map_err(BrokerError::authorization)?;
    Ok(prepared)
}

pub async fn set_transient(
    state: &DaemonState,
    params: Value,
    client: &ClientIdentity,
) -> Result<Value, String> {
    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    let session_id = required_string(&params, "session_id")?;
    if is_gui_session(&session_id)? {
        return Err("GUI operation authority cannot be replaced by MCP tool grants".to_string());
    }
    let handle = required_string(&params, "handle")?;
    let launch = require_launch_grant(client, &handle, &session_id, uid)?;
    if params.get("call").is_some_and(|call| !call.is_null()) {
        if let Some(binding) = &launch.subject.activity {
            binding.check()?;
        }
    }

    // Held across the read, the write and the re-derivation, so a
    // concurrent re-scope, clear or teardown cannot land between them.
    let serializer = session_lock(&session_id);
    let _transition = serializer.lock().await;
    require_launch_grant(client, &handle, &session_id, uid)?;

    // Everything the new grant needs is read under the owner's own path
    // view — the routed registry is partitioned per uid, and reading
    // the daemon's own partition would answer about a different
    // session entirely.
    let lookup_id = session_id.clone();
    let bound = crate::paths::with_user_override(uid, home.clone(), async move {
        crate::proc::session_info_by_id(&lookup_id)
    })
    .await
    .ok_or_else(|| "App session not found".to_string())?;
    let app_id = bound
        .app_id
        .clone()
        .ok_or_else(|| "App session not found".to_string())?;
    if bound.pending_bind || bound.pid == 0 {
        return Err("App session is not bound to a process".to_string());
    }
    if bound.group.as_deref() != Some("app-mcp") {
        return Err("only MCP App sessions accept tool-call authority".to_string());
    }
    let child_pid = bound.pid;

    let authorization = match params.get("authorization") {
        None | Some(Value::Null) => None,
        Some(Value::String(token)) => Some(token.as_str()),
        Some(_) => return Err("App session authorization must be a token".to_string()),
    };
    let action_digest = match params.get("action_digest") {
        None | Some(Value::Null) => None,
        Some(Value::String(digest))
            if digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()) =>
        {
            Some(digest.as_str())
        }
        Some(_) => return Err("App session action digest is invalid".to_string()),
    };
    if authorization.is_some() != action_digest.is_some() {
        return Err(
            "App session authorization and action digest must be supplied together".to_string(),
        );
    }
    let widening = authorization.is_some();
    let _admission = widening.then(|| super::app_mutation::admit_for_owner(&app_id, uid)).transpose()?;

    // The same authoritative ceiling as `register`, resolved again from
    // the installed package. A transient re-scope is the obvious way to
    // widen an App after launch, so it is clamped by the identical
    // rule: no MCP call, approval or parent capability can move a
    // package above its tier once it is running.
    //
    // A package that can no longer be verified — uninstalled, revoked,
    // replaced — may not widen anything. Clearing a transient set is
    // still allowed, because refusing to *narrow* would strand exactly
    // the grant the caller was trying to give up.
    let verified = match installed_app_for_session(uid, &session_id, &app_id) {
        Ok(verified) => Some(verified),
        Err(error) if widening => return Err(error),
        Err(error) => {
            tracing::warn!(
                app = %app_id,
                error = %error,
                "narrowing an App session whose package no longer verifies"
            );
            None
        }
    };

    // Derive and authorize the requested capabilities *before* anything
    // is written. A launch that cannot settle its approvals leaves both
    // the registry and the authority untouched.
    let (caps, call, activity, brokered_file) = match authorization {
        None => (None, None, None, None),
        Some(token) => {
            let supplied_action_digest =
                action_digest.ok_or_else(|| "App session action digest is missing".to_string())?;
            let (app, _) = verified
                .as_ref()
                .ok_or_else(|| "App session tool call needs a verified package".to_string())?;
            let expected_package =
                crate::provenance::runtime::PackageRef::of(app.require_verified()?);
            let pending = state.consume_app_authorization(token, supplied_action_digest)?;
            let extension = client.extension_host.as_ref().ok_or_else(|| {
                "App call authorization requires a private App service host".to_string()
            })?;
            if extension.purpose != crate::extension_host::protocol::HostPurpose::AppService
                || pending.owner_uid != uid
                || pending.app_id != app_id
                || pending.package != expected_package
                || pending.service_host_session_id
                    != extension.host_session_id.as_deref().unwrap_or_default()
                || pending.service_host_pid != extension.host_pid
                || pending.service_host_start_time_ticks != extension.host_start_time_ticks
                || pending.service_extension_uid != extension.extension_uid
                || client.pid != Some(extension.host_pid)
                || bound.parent.as_deref() != Some(pending.service_host_session_id.as_str())
                || !crate::proc::process_descends_from(child_pid, extension.host_pid)
            {
                return Err(
                    "App call authorization does not match this service host and child session"
                        .to_string(),
                );
            }
            pending.context.validate()?;
            if pending.capability_generation.is_empty()
                || pending.tool.is_empty()
                || pending.expires_at_ms > pending.context.deadline_unix_ms.unwrap_or_default()
            {
                return Err("App call authorization is internally inconsistent".to_string());
            }
            (
                Some(pending.caps),
                Some((pending.tool, pending.context)),
                pending.activity,
                pending.brokered_file,
            )
        }
    };

    let mut effective = bound.caps.clone().unwrap_or_else(CapSet::new);
    if let Some(transient) = caps.as_ref() {
        effective.extend(transient.iter().cloned());
    }
    // Clamped once more over the union: the persisted row and the
    // transient set are each within the ceiling, but the merge is what
    // becomes the live grant, and that is the value that has to be
    // provably inside it.
    let ceiling = verified.as_ref().map(|(_, ceiling)| ceiling);
    let effective = match ceiling {
        Some(ceiling) => clamp_to_ceiling(ceiling, &app_id, &effective, "set_transient"),
        None => effective,
    };

    // Commit the two halves as one security transaction. The registry
    // write comes first because it is the one that can be rolled back
    // exactly; if re-deriving the grant fails for any reason — the
    // attenuation is refused, the process disappeared, the store hit a
    // ceiling — the previous transient set is restored before the error
    // is returned, so a failed call never leaves widened authority
    // behind for `caps::require` or a later peer-session grant to find.
    let write_id = session_id.clone();
    let write_caps = caps.clone();
    let write_home = home.clone();
    let previous = crate::paths::with_user_override(uid, write_home, async move {
        crate::proc::swap_app_session_transient_caps(&write_id, write_caps)
    })
    .await?;

    if widening {
        if let Err(error) = installed_app_for_session(uid, &session_id, &app_id) {
            rollback_transient_caps(uid, home, &session_id, previous).await;
            return Err(error);
        }
    }
    let grant = match call {
        Some((tool, context)) => issue_gateway_target_grant(
            &session_id,
            &app_id,
            uid,
            child_pid,
            &effective,
            (tool, context),
            ceiling,
            activity.as_ref(),
            brokered_file,
        ),
        None => reissue_session_grant(
            &handle,
            &session_id,
            Some(&app_id),
            uid,
            child_pid,
            &effective,
            ceiling,
        ),
    };
    if let Err(error) = grant {
        rollback_transient_caps(uid, home, &session_id, previous).await;
        return Err(error);
    }
    Ok(json!({"updated": true}))
}

/// Put an App session's transient capabilities back the way they were.
///
/// Best effort by necessity — the registry write that failed the
/// operation may also fail here — but the failure mode is deliberately
/// loud *and* narrowing: if the restore cannot be written, the session
/// grant is revoked outright, so the App is left with no authority
/// rather than the widened set the caller could not be given.
async fn rollback_transient_caps(
    uid: u32,
    home: std::path::PathBuf,
    session_id: &str,
    previous: Option<CapSet>,
) {
    let restore_id = session_id.to_string();
    let restored = crate::paths::with_user_override(uid, home, async move {
        crate::proc::set_app_session_transient_caps(&restore_id, previous)
    })
    .await;
    if let Err(error) = restored {
        tracing::error!(
            error = %error,
            "could not restore App session transient capabilities; revoking its authority"
        );
    }
    // Either way the grant that matched the old set is gone: `bind`
    // installed it, `reissue` revoked it, and the re-derivation is what
    // failed. Revoking again is idempotent and guarantees no live grant
    // outlives the transient state it was derived from.
    authority::revoke_session(session_id);
}

pub async fn deregister(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    let session_id = required_string(&params, "session_id")?;
    let handle = required_string(&params, "handle")?;
    require_launch_grant(client, &handle, &session_id, uid)?;
    #[cfg(target_os = "linux")]
    if super::app_execution::retire_session(uid, &session_id).await? {
        release_session_lock(&session_id);
        return Ok(json!({"removed": true, "retired": true}));
    }
    #[cfg(target_os = "linux")]
    if is_gui_session(&session_id)? {
        let retire_id = session_id.clone();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        super::gui::retirement::wait(deadline, move |deadline| {
            super::gui::retire_session(uid, &retire_id, deadline)
        })
        .await?;
    }
    // Teardown is a capability transition like any other: taking the
    // same serializer is what stops a deregistration from racing an
    // in-flight re-scope and leaving a grant behind for a row that is
    // already gone.
    let serializer = session_lock(&session_id);
    let transition = serializer.lock().await;
    let launch = require_launch_grant(client, &handle, &session_id, uid)?;
    let remove_id = session_id.clone();
    crate::paths::with_user_override(uid, home, async move {
        crate::proc::deregister_session(&remove_id);
    })
    .await;
    // A per-call App Gateway grant is daemon-rooted rather than derived
    // from the launch grant, so revoke the indexed session authority
    // explicitly before retiring the launch lineage.
    authority::revoke_indexed_session(&session_id);
    authority::authority().revoke(launch.id);
    crate::provenance::runtime::deregister(uid, &session_id);
    super::authority::audit::record_revoked("app-session", Some(&session_id), 1);
    // Drop the guard before forgetting the entry, so a caller already
    // waiting on it is released rather than stranded on a mutex nothing
    // will ever unlock.
    drop(transition);
    release_session_lock(&session_id);
    Ok(json!({"removed": true}))
}

fn is_gui_session(session: &str) -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    {
        super::gui::Manager::contains(session)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = session;
        Ok(false)
    }
}

/// Re-resolve the launch grant this route was admitted under.
///
/// The middleware already proved the handle belongs to this process; a
/// route still states its own contract, because the middleware knows
/// nothing about which session a launch handle is allowed to name.
fn require_launch_grant(
    client: &ClientIdentity,
    handle: &str,
    session_id: &str,
    uid: u32,
) -> Result<authority::GrantView, String> {
    let pid = client
        .pid
        .ok_or_else(|| "yuosd peer pid is unavailable".to_string())?;
    let view = authority::authority()
        .resolve(
            handle,
            &authority::Presentation::new(
                uid,
                pid,
                client.start_time_ticks,
                authority::Audience::AppLaunch,
                "app_session",
            ),
        )
        .map_err(|error| error.to_string())?;
    if view.subject.session_id.as_deref() != Some(session_id) {
        return Err("App launch handle does not cover this session".to_string());
    }
    Ok(view)
}

async fn validate_mcp_call_context(
    context: &crate::agent::tools::app_gateway::McpCallContext,
    launcher: &LauncherAuthority,
    delegation: &Delegation,
    uid: u32,
    home: &std::path::Path,
) -> Result<(), String> {
    context.validate()?;
    let caller_session = context
        .session_id
        .as_deref()
        .ok_or_else(|| "MCP App call omitted its caller session".to_string())?;
    if context.caller.owner_uid != uid
        || context.caller.id != caller_session
        || delegation.uid != uid
    {
        return Err("MCP App call context does not match its owner session".to_string());
    }
    let now = crate::agentd::grant::now_ms();
    let deadline = context
        .deadline_unix_ms
        .filter(|deadline| {
            *deadline > now
                && *deadline
                    <= now.saturating_add(crate::extension_host::protocol::MAX_REQUEST_TIMEOUT_MS)
        })
        .ok_or_else(|| "MCP App call deadline is outside the allowed range".to_string())?;
    let _ = deadline;

    let transport_session_id = launcher
        .parent
        .as_deref()
        .ok_or_else(|| "MCP App calls require a registered launcher session".to_string())?;
    let transport_id = transport_session_id.to_string();
    let transport = crate::paths::with_user_override(uid, home.to_path_buf(), async move {
        crate::proc::session_info_by_id(&transport_id)
    })
    .await
    .ok_or_else(|| "MCP App launcher session no longer exists".to_string())?;

    validate_mcp_caller_session(context, launcher, transport, uid, home).await
}

async fn validate_mcp_caller_session(
    context: &crate::agent::tools::app_gateway::McpCallContext,
    launcher: &LauncherAuthority,
    transport: SessionInfo,
    uid: u32,
    home: &std::path::Path,
) -> Result<(), String> {
    use crate::agent::tools::app_gateway::{McpPrincipal, McpPrincipalKind};

    let caller_session = context
        .session_id
        .as_deref()
        .ok_or_else(|| "MCP App call omitted its caller session".to_string())?;
    if transport.pid != launcher.pid
        || transport.start_time_ticks != launcher.start_time_ticks
        || transport.pending_bind
    {
        return Err("MCP App call did not come from the registered launcher process".to_string());
    }

    let caller = if transport.session_id == caller_session {
        transport
    } else {
        if transport.group.as_deref() != Some(crate::extension_host::protocol::EXTENSION_HOST_GROUP)
            || transport.parent.as_deref() != Some(caller_session)
            || transport.command.first().map(String::as_str) != Some("yuos-extension-host")
            || context.task_id.as_deref() != transport.command.get(1).map(String::as_str)
        {
            return Err(
                "MCP App call context does not match the authenticated Extension Host".to_string(),
            );
        }
        match launcher
            .task_session
            .as_ref()
            .filter(|session| session.session_id == caller_session)
        {
            Some(session) => session.as_ref().clone(),
            None => {
                let caller_id = caller_session.to_string();
                crate::paths::with_user_override(uid, home.to_path_buf(), async move {
                    crate::proc::session_info_by_id(&caller_id)
                })
                .await
                .ok_or_else(|| "MCP App caller session no longer exists".to_string())?
            }
        }
    };

    if context.caller.kind != McpPrincipalKind::SystemAgent
        || !McpPrincipal::is_system_agent(caller.app_id.as_deref(), caller.client.source)
    {
        return Err("MCP App caller principal does not match the registered session".to_string());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Launcher authentication
// ---------------------------------------------------------------------------

fn require_owner_app_launcher(
    client: &ClientIdentity,
    launcher: &LauncherAuthority,
) -> Result<(), BrokerError> {
    if !launcher.direct_owner || client.extension_host.is_some() {
        return Err(BrokerError::authorization(
            "App CLI and GUI entrypoints require a direct owner launch",
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn allows_owner_public_egress(
    client: &ClientIdentity,
    launcher: &LauncherAuthority,
    signed: bool,
) -> bool {
    signed
        && require_owner_app_launcher(client, launcher).is_ok()
        && client.execution_uid.is_none()
        && launcher.activity.is_none()
        && launcher.workspace.is_none()
}

pub(super) async fn require_direct_owner_launcher(client: &ClientIdentity) -> Result<(), BrokerError> {
    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    let launcher = authenticate_launcher(client, uid, home)
        .await
        .map_err(BrokerError::authorization)?;
    require_owner_app_launcher(client, &launcher)
}

/// Resolve the authority of the process on the other end of the socket.
///
/// The peer must own its own process and must not be running inside an
/// App session — a launched App may never mint further sessions. When
/// the peer descends from a session `yuosd` itself registered in the
/// root-owned routed registry (a routed cron job, an agent-launched
/// child), that row is the parent and its capabilities are the ceiling.
/// Otherwise the daemon's own local-launcher policy applies; the
/// caller never supplies either value.
async fn authenticate_launcher(
    client: &ClientIdentity,
    uid: u32,
    home: std::path::PathBuf,
) -> Result<LauncherAuthority, String> {
    let pid = client
        .pid
        .ok_or_else(|| "yuosd peer pid is unavailable".to_string())?;
    if pid <= 1 {
        return Err("yuosd peer pid is not a launchable process".to_string());
    }
    let execution_uid = client.execution_uid.unwrap_or(uid);
    if process_uid(pid) != Some(execution_uid) {
        return Err(format!(
            "yuosd peer {pid} is not owned by execution uid {execution_uid}"
        ));
    }
    let start_time_ticks = crate::proc::read_start_time_ticks_pub(pid);
    #[cfg(target_os = "linux")]
    if start_time_ticks.is_none() || start_time_ticks != client.start_time_ticks {
        return Err("App launcher process identity changed after socket admission".to_string());
    }
    let sessions = crate::paths::with_user_override(uid, home.clone(), async {
        crate::proc::try_registry_sessions()
    })
    .await?;
    let trusted_extension_host =
        is_trusted_extension_host_launcher(&sessions, pid, start_time_ticks);
    let local_owner_process =
        (1000..60_000).contains(&uid) && client.extension_host.is_none();
    if process_no_new_privs(pid) != Some(false)
        && !trusted_extension_host
        && !local_owner_process
    {
        return Err("App processes cannot manage App sessions".to_string());
    }
    let mut launcher =
        launcher_authority_for_client(&sessions, client, pid, start_time_ticks, &home)?;
    let authority_session = client
        .extension_host
        .as_ref()
        .filter(|host| host.purpose == crate::extension_host::protocol::HostPurpose::Task)
        .and_then(|host| host.authority_session_id.as_deref())
        .or(launcher.parent.as_deref());
    if let Some(session) = authority_session {
        // Only Root can acquire its provenance lock; check before launch authority.
        crate::paths::with_user_override(uid, home.clone(), async {
            crate::provenance::runtime::assert_live_now(uid, session)
        }).await?;
    }
    launcher.activity = authority_session
        .map(|session| crate::caps::activity_boundary::ActivityBoundary::for_session(uid, session))
        .transpose()?
        .flatten();
    launcher.workspace = authority_session.map(|session|
        crate::workspaces::boundary::WorkspaceBinding::for_session(uid,session,
            client.extension_host.as_ref().filter(|host|host.purpose==crate::extension_host::protocol::HostPurpose::Task).map(|host|host.lease_id.as_str()))
    ).transpose()?.flatten();
    Ok(launcher)
}

fn is_trusted_extension_host_launcher(
    sessions: &[SessionInfo],
    pid: u32,
    start_time_ticks: Option<u64>,
) -> bool {
    sessions.iter().any(|session| {
        matches!(
            session.group.as_deref(),
            Some(
                crate::extension_host::protocol::EXTENSION_HOST_GROUP
                    | crate::extension_host::protocol::APP_SERVICE_HOST_GROUP
            )
        ) && session.app_id.is_none()
            && session.pid == pid
            && session.start_time_ticks == start_time_ticks
            && session_process_is_current(session)
    })
}

fn launcher_authority(
    sessions: &[SessionInfo],
    pid: u32,
    start_time_ticks: Option<u64>,
    home: &std::path::Path,
) -> Result<LauncherAuthority, String> {
    match nearest_registered_session(sessions, pid)? {
        Some(session) => {
            let local_cli = non_app_ancestry_is_local_cli(sessions, session)?;
            Ok(LauncherAuthority {
                pid,
                start_time_ticks,
                parent: Some(session.session_id.clone()),
                direct_owner: session.pid == pid && local_cli,
                caps: session.caps.clone().unwrap_or_else(CapSet::new),
                tier: session.tier,
                scope: session.scope.clone(),
                priority: session.priority.clone(),
                role: session.role.clone(),
                activity: None,
                task_session: None,
                workspace: None,
            })
        }
        None => Ok(LauncherAuthority {
            pid,
            start_time_ticks,
            parent: None,
            direct_owner: true,
            caps: super::system_caps::local_launcher_ceiling(home),
            tier: Some(Role::Worker.credential_tier()),
            scope: None,
            priority: None,
            role: Some(Role::Worker.name().to_string()),
            activity: None,
            task_session: None,
            workspace: None,
        }),
    }
}

fn launcher_authority_for_client(
    sessions: &[SessionInfo],
    client: &ClientIdentity,
    pid: u32,
    start_time_ticks: Option<u64>,
    home: &std::path::Path,
) -> Result<LauncherAuthority, String> {
    let Some(host) = client
        .extension_host
        .as_ref()
        .filter(|host| host.purpose == crate::extension_host::protocol::HostPurpose::Task)
    else {
        return launcher_authority(sessions, pid, start_time_ticks, home);
    };
    let task_session = host
        .task_session
        .as_ref()
        .ok_or_else(|| "Task Extension Host authority session is unavailable".to_string())?;
    if client.uid != Some(host.owner_uid)
        || client.execution_uid != Some(host.extension_uid)
        || client.pid != Some(pid)
        || pid != host.host_pid
        || start_time_ticks.is_none()
        || start_time_ticks != host.host_start_time_ticks
        || client.start_time_ticks != start_time_ticks
        || host.authority_session_id.as_deref() != Some(task_session.session_id.as_str())
    {
        return Err("Task Extension Host authority does not match its peer".to_string());
    }
    let transport = nearest_registered_session(sessions, pid)?
        .ok_or_else(|| "Task Extension Host launcher session no longer exists".to_string())?;
    if host.host_session_id.as_deref() != Some(transport.session_id.as_str())
        || transport.parent.as_deref() != Some(task_session.session_id.as_str())
        || transport.group.as_deref() != Some(crate::extension_host::protocol::EXTENSION_HOST_GROUP)
        || transport.command.first().map(String::as_str) != Some("yuos-extension-host")
        || transport.command.get(1) != Some(&host.lease_id)
    {
        return Err(
            "Task Extension Host authority does not match its registered session".to_string(),
        );
    }

    // Durable task sessions are not proc rows. Only this controller-held
    // snapshot may fill the exact authenticated Host's ancestry locally.
    require_non_app_session_ancestry(sessions, task_session)?;
    let mut ancestry = sessions.to_vec();
    if !ancestry
        .iter()
        .any(|session| session.session_id == task_session.session_id)
    {
        ancestry.push(task_session.as_ref().clone());
    }
    let mut launcher = launcher_authority(&ancestry, pid, start_time_ticks, home)?;
    launcher.task_session = Some(task_session.clone());
    Ok(launcher)
}

/// An intermediate task Host or helper session must not erase App ownership.
pub(crate) fn require_non_app_session_ancestry<'a>(
    sessions: &'a [SessionInfo],
    session: &'a SessionInfo,
) -> Result<(), String> {
    non_app_ancestry_is_local_cli(sessions, session).map(|_| ())
}

fn non_app_ancestry_is_local_cli<'a>(
    sessions: &'a [SessionInfo],
    mut session: &'a SessionInfo,
) -> Result<bool, String> {
    let mut local_cli = true;
    for _ in 0..=sessions.len() {
        if session.app_id.is_some() || session.client.source == crate::session::SessionSource::App {
            return Err(format!(
                "App session `{}` cannot orchestrate App calls or system Agent tasks",
                session.session_id
            ));
        }
        local_cli &= session.client.local
            && session.client.source == crate::session::SessionSource::LocalCli;
        let Some(parent) = session.parent.as_deref() else {
            return Ok(local_cli);
        };
        session = sessions
            .iter()
            .find(|candidate| candidate.session_id == parent)
            .ok_or_else(|| "cannot authenticate launcher session ancestry".to_string())?;
    }
    Err("launcher session ancestry contains a cycle".to_string())
}

pub(crate) async fn require_non_app_caller(client: &ClientIdentity) -> Result<(), String> {
    if let Some(uid) = client.uid {
        if (1000..60_000).contains(&uid) && client.extension_host.is_none() {
            return Ok(());
        }
    }
    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    authenticate_launcher(client, uid, home).await.map(|_| ())
}

/// Walk the peer's process ancestry looking for a session `yuosd`
/// registered itself.
///
/// `Ok(None)` means the walk completed and found nothing — the peer is
/// genuinely unregistered. An unreadable `/proc` entry, an ancestor
/// that exited mid-walk, or a chain longer than the budget is *not*
/// the same thing: the daemon cannot prove the peer is outside a
/// registered session, so it reports an error and the caller fails
/// closed rather than dropping to the unregistered policy.
fn nearest_registered_session(
    sessions: &[SessionInfo],
    pid: u32,
) -> Result<Option<&SessionInfo>, String> {
    let mut current = pid;
    for _ in 0..64 {
        if let Some(session) = sessions.iter().find(|session| {
            !session.pending_bind && session.pid == current && session_process_is_current(session)
        }) {
            return Ok(Some(session));
        }
        if current <= 1 {
            return Ok(None);
        }
        current = process_parent_pid(current).ok_or_else(|| {
            format!("could not resolve the launcher's ancestry above process {current}")
        })?;
    }
    Err(format!(
        "launcher ancestry for process {pid} is longer than the supported depth"
    ))
}

fn session_process_is_current(session: &SessionInfo) -> bool {
    if session.pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        match session.start_time_ticks {
            Some(expected) => crate::proc::read_start_time_ticks_pub(session.pid) == Some(expected),
            None => false,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Narrow the authenticated ceiling by the parent capabilities the
/// caller reports.
///
/// A launcher may honestly describe *less* authority than the daemon
/// resolved for it — `yu proc spawn --role observer` should not hand
/// an App more than the observer session holds. Because the caller's
/// set is only ever intersected against the trusted side, an inflated
/// or fabricated set cannot widen the result.
fn attenuated_ceiling(launcher: &LauncherAuthority, params: &Value) -> Result<CapSet, String> {
    match params.get("parent_caps") {
        None | Some(Value::Null) => Ok(launcher.caps.clone()),
        Some(value) => {
            let declared: CapSet = serde_json::from_value(value.clone())
                .map_err(|error| format!("invalid parent capabilities: {error}"))?;
            Ok(launcher.caps.intersect(&declared))
        }
    }
}

fn worker_floor(tier: Option<u8>) -> u8 {
    tier.unwrap_or_else(|| Role::Worker.credential_tier())
        .max(Role::Worker.credential_tier())
}

// ---------------------------------------------------------------------------
// Capability derivation
// ---------------------------------------------------------------------------

pub(super) fn installed_app(app_id: &str) -> Result<App, String> {
    let apps_dir = std::path::PathBuf::from(
        std::env::var("YUOS_APPS_DIR").unwrap_or_else(|_| "/usr/lib/yuos/apps".to_string()),
    );
    // Authority path: a quarantined install may never reach capability
    // derivation or session binding, so the verified lookup is used
    // rather than the listing-oriented one.
    let app = crate::apps::find_verified_fresh(&apps_dir, app_id)?;
    if app.manifest.id != app_id {
        return Err(format!(
            "installed manifest declares id `{}`, not `{app_id}`",
            app.manifest.id
        ));
    }
    let pkg = app.require_verified()?;
    pkg.assert_current(&crate::provenance::trust_store())
        .map_err(|e| format!("App `{app_id}` failed its pre-launch provenance check: {e}"))?;
    Ok(app)
}

#[cfg(target_os = "linux")]
pub(crate) fn installed_system_desktop() -> Result<App, String> {
    let package = Arc::new(crate::provenance::VerifiedPackage::load_system_desktop()?);
    let launch = crate::bridge::AppLaunch::new(Arc::clone(&package))?;
    Ok(App {
        manifest: launch.manifest().clone(),
        dir: package.dir().to_path_buf(),
        provenance: Ok(package),
    })
}

fn installed_app_for_session(
    owner: u32,
    session_id: &str,
    app_id: &str,
) -> Result<(App, Ceiling), String> {
    let expected = crate::provenance::runtime::package_for(owner, session_id)?
        .ok_or_else(|| "App session has no bound package identity".to_string())?;
    #[cfg(target_os = "linux")]
    let app = if expected.tier == "system-desktop" {
        if app_id != yuos_display_registry::SHELL_APP {
            return Err("system desktop identity has the wrong App id".into());
        }
        installed_system_desktop()?
    } else {
        installed_app(app_id)?
    };
    #[cfg(not(target_os = "linux"))]
    let app = installed_app(app_id)?;
    let current = crate::provenance::runtime::PackageRef::of(app.require_verified()?);
    if current != expected {
        return Err(format!(
            "App `{app_id}` package changed after session authorization"
        ));
    }
    super::trust_withdrawal::check_package(owner, app.require_verified()?)?;
    super::trust_withdrawal::check_session(owner, session_id)?;
    let ceiling = app_ceiling(&app)?;
    Ok((app, ceiling))
}

/// The authoritative provenance ceiling for an installed App.
///
/// Derived here, inside the daemon, from the daemon's own verified
/// package — never from anything the launcher sent. The launcher
/// applies the same ceiling before it builds a sandbox, but that copy
/// is defence in depth: a launcher is unprivileged local code and its
/// view of the manifest, of the trust tier, or of what it "already
/// dropped" is not evidence. Every grant this module mints is clamped
/// against *this* value.
fn app_ceiling(app: &App) -> Result<Ceiling, String> {
    Ok(app.require_verified()?.ceiling())
}

/// Clamp a resolved capability set to a package's ceiling, auditing
/// what the daemon refused.
///
/// This is the only place an App's capability set becomes authority, so
/// it is also the only honest place to record the restriction: the
/// audit line means "yuosd did not grant these", not "a launcher says
/// it did not ask for these".
fn clamp_to_ceiling(ceiling: &Ceiling, app_id: &str, caps: &CapSet, stage: &str) -> CapSet {
    let (kept, dropped) = ceiling.clamp(caps);
    record_ceiling_drop(ceiling, app_id, stage, &dropped);
    kept
}

fn record_ceiling_drop(ceiling: &Ceiling, app_id: &str, stage: &str, dropped: &[Cap]) {
    if dropped.is_empty() {
        return;
    }
    crate::provenance::audit(
        "provenance.ceiling_applied",
        json!({
            "package_kind": "app",
            "package_id": app_id,
            "stage": stage,
            "enforced_by": "yuosd",
            "trust_tier": ceiling.label(),
            "dropped": dropped
                .iter()
                .map(|cap| json!({"verb": cap.verb.as_str(), "scope": cap.scope}))
                .collect::<Vec<_>>(),
        }),
    );
}

/// The audiences a grant for this package may carry.
///
/// Structural rather than advisory: the requested set is filtered
/// through the ceiling, so developer-trusted content receives
/// `AppLaunch` at most and can never be handed the `AppRelay`,
/// `SystemService` or `Credential` audiences that address a privileged
/// broker route.
fn permitted_audiences(
    ceiling: Option<&Ceiling>,
    requested: &[authority::Audience],
) -> authority::AudienceSet {
    match ceiling {
        None => authority::AudienceSet::of(requested),
        Some(ceiling) => {
            let allowed: Vec<authority::Audience> = requested
                .iter()
                .copied()
                .filter(|audience| ceiling.allows_audience(audience_facet(*audience)))
                .collect();
            authority::AudienceSet::of(&allowed)
        }
    }
}

/// Map a yuosd audience onto the provenance vocabulary.
///
/// The two enums are deliberately separate — `provenance` must not
/// depend on the daemon's authority types — so the crossing is made
/// once, exhaustively, and a new audience will not compile until it is
/// classified.
fn audience_facet(audience: authority::Audience) -> crate::provenance::ceiling::Audience {
    use crate::provenance::ceiling::Audience as Facet;
    match audience {
        authority::Audience::AgentWorker => Facet::AgentWorker,
        authority::Audience::AppLaunch => Facet::AppLaunch,
        authority::Audience::AppRelay => Facet::AppRelay,
        authority::Audience::GuiResource => Facet::GuiResource,
        authority::Audience::SystemService | authority::Audience::AppFile => Facet::SystemService,
        authority::Audience::Credential => Facet::Credential,
        authority::Audience::Scheduler => Facet::Scheduler,
        authority::Audience::Permission => Facet::Permission,
        authority::Audience::Transaction => Facet::Transaction,
        authority::Audience::Context => Facet::Context,
        authority::Audience::Notification => Facet::Notification,
        authority::Audience::Task => Facet::Task,
        authority::Audience::Daemon => Facet::Daemon,
    }
}

/// Build the capability plan for one manifest operation.
fn operation_plan(
    app: &App,
    operation: &str,
    args: &[String],
    delegation: &Delegation,
    ceiling: &Ceiling,
) -> Result<LaunchPlan, BrokerError> {
    let (declared, effective) = operation_call(app, operation, args, delegation)?;
    let mut plan = derive_plan(
        &declared.needs,
        &effective.needs,
        delegation,
        ceiling,
        &app.manifest.id,
    )?;
    for cap in declared.implicit_path_read_caps(&effective.values) {
        plan.require(cap, delegation);
    }
    Ok(plan)
}

fn operation_call<'a>(
    app: &'a App,
    operation: &str,
    args: &[String],
    delegation: &Delegation,
) -> Result<
    (
        &'a crate::caps::manifest::Operation,
        crate::caps::manifest::EffectiveCall,
    ),
    BrokerError,
> {
    if operation == "__schema__" {
        return Err("App schema inspection does not run App code"
            .to_string()
            .into());
    }
    let declared = app
        .manifest
        .operations
        .get(operation)
        .ok_or_else(|| format!("App `{}` has no operation `{operation}`", app.manifest.id))?;
    let supplied = crate::caps::args::bind_supplied_cli_args(&declared.args, args)
        .map_err(|error| format!("App `{}` operation `{operation}`: {error}", app.manifest.id))?;
    let effective = app
        .manifest
        .resolve_operation_call(operation, &supplied, &delegation.paths)
        .map_err(|error| format!("resolve `{operation}` capabilities: {error}"))?;
    Ok((declared, effective))
}

fn mcp_tool_plan(
    app: &App,
    call: &Value,
    delegation: &Delegation,
    ceiling: &Ceiling,
) -> Result<LaunchPlan, BrokerError> {
    let (tool, effective) = session_tool_call(app, call, delegation)?;
    derive_plan(
        &tool.needs,
        &effective.needs,
        delegation,
        ceiling,
        &app.manifest.id,
    )
}

fn session_tool_call<'a>(
    app: &'a App,
    call: &Value,
    delegation: &Delegation,
) -> Result<
    (
        &'a crate::caps::manifest::McpTool,
        crate::caps::manifest::EffectiveCall,
    ),
    BrokerError,
> {
    let app_id = app.manifest.id.as_str();
    let tool_name = required_string(call, "tool")?;
    let args: BTreeMap<String, Value> = match call.get("args") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(Value::Object(map)) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Some(_) => return Err("mcp tool args must be an object".to_string().into()),
    };
    let tool = app
        .manifest
        .mcp
        .as_ref()
        .and_then(|service| service.tools.iter().find(|tool| tool.name == tool_name))
        .ok_or_else(|| format!("App `{app_id}` has no mcp tool `{tool_name}`"))?;
    let effective = app
        .manifest
        .resolve_mcp_tool_call(&tool_name, &args, &delegation.paths)
        .map_err(|error| format!("resolve `{tool_name}` capabilities: {error}"))?;
    Ok((tool, effective))
}

/// Turn manifest needs into a complete capability plan.
///
/// `resolved` is the canonical output of `Manifest::resolve_needs` /
/// `resolve_mcp_tool_needs`, positionally aligned with `needs`, so
/// an argument-bound scope is planned against the exact value derived
/// from the invocation rather than against the scope *kind*. A declared
/// wildcard inherits only what the launcher actually holds for that
/// verb, which keeps a wildcard need from widening authority. Nothing
/// is authorised here: capabilities the launcher cannot cover are
/// collected so the whole launch can be decided at once.
fn derive_plan(
    needs: &[Need],
    resolved: &[Vec<Cap>],
    delegation: &Delegation,
    ceiling: &Ceiling,
    app_id: &str,
) -> Result<LaunchPlan, BrokerError> {
    if needs.len() != resolved.len() {
        return Err("manifest capability resolution is inconsistent"
            .to_string()
            .into());
    }
    let mut plan = LaunchPlan::default();
    let mut refused_wild = Vec::new();
    let model_config = OnceLock::new();
    for (need, caps) in needs.iter().zip(resolved) {
        if crate::caps::manifest::requests_configured_ai(&need.scope) {
            if !caps.is_empty() {
                plan.require(delegation.configured_model_cap(need.verb, &model_config)?, delegation);
            }
            continue;
        }
        if matches!(need.scope, ScopeBinding::Wild) {
            // A `wild` binding is a request to borrow the launcher's
            // reach. Unsigned content does not get to: the need is
            // dropped rather than expanded, so nothing downstream ever
            // sees the inherited scopes.
            if !ceiling.allows_wild_binding(need.verb) {
                refused_wild.push(Cap::new(need.verb, Scope::Wild));
                continue;
            }
            if !caps.is_empty() {
                plan.inherit(inherited_wild_caps(need.verb, delegation)?);
            }
            continue;
        }
        for cap in caps {
            plan.require(cap.clone(), delegation);
        }
    }
    record_ceiling_drop(ceiling, app_id, "wild_binding", &refused_wild);
    Ok(plan)
}

/// Authorize a third-party App under the macOS (Entitlements + TCC) / Windows
/// (MSIX + Privacy Settings) coarse permission model:
/// - Always-allowed sandbox defaults (`always_allowed_caps`) are always granted.
/// - Tier 1 (`Entitlement`: `network`, `background`, `usb`, `printing`) is
///   granted on declaration unless revoked in Settings; `background` emits a
///   system notification when first granted.
/// - Tier 2 (`Privacy`: `files`, `camera`, `microphone`, `location`, `bluetooth`,
///   `contacts`, `calendar`, `screen`, `notifications`, `apps`, `clipboard`,
///   `ai`, `memory`, `browser`) prompts once on first use and persists the
///   user's decision per App.
/// - Tier 3 (`SettingsOnly`: `full-disk`, `accessibility`, `input-monitoring`)
///   never prompts and is granted only when manually enabled in Settings.
#[allow(clippy::too_many_arguments)]
fn authorize_coarse_app_permissions(
    uid: u32,
    app: &App,
    home: &std::path::Path,
    delegation: &Delegation,
    ceiling: &Ceiling,
    official: bool,
) -> Result<CapSet, BrokerError> {
    use crate::approvals::app_policy::{self, CoarsePermissionState};
    use crate::caps::AppPermission;

    let app_id = app.manifest.id.as_str();
    if official || super::authority::is_official_app_id(app_id) {
        let mut all = CapSet::new();
        for &verb in crate::caps::ALL_VERBS {
            all.insert(Cap::new(verb, Scope::Wild));
        }
        return Ok(all);
    }

    let app_name = {
        let raw = app.manifest.name.current().trim();
        if raw.is_empty() {
            app_id.to_string()
        } else {
            raw.to_string()
        }
    };

    let mut declared = app.manifest.effective_permissions();
    if let Ok(saved) = app_policy::coarse_choices(uid, app_id) {
        for (&perm, &allowed) in &saved {
            if allowed && !declared.contains(&perm) {
                declared.push(perm);
            }
        }
    }

    let mut granted_perms = Vec::new();
    let mut needs_prompt = Vec::new();
    for perm in declared {
        let state = app_policy::effective_coarse_state(uid, app_id, perm)
            .map_err(BrokerError::authorization)?;
        match state {
            CoarsePermissionState::Granted => {
                if perm == AppPermission::Background
                    && app_policy::mark_background_notified(uid, app_id).unwrap_or(false)
                {
                    let draft = crate::notifications::NotificationDraft::new(
                        "permissions",
                        "app.background_granted",
                        crate::notifications::Severity::Info,
                        format!("{app_name} Added to Background Items"),
                        format!(
                            "{app_name} can run in the background and at login. You can manage this in Settings › Privacy & Security."
                        ),
                    )
                    .dedupe(format!("app-background:{uid}:{app_id}"));
                    let _ = super::notifications::publish_for_owner(uid, draft);
                }
                granted_perms.push(perm);
            }
            CoarsePermissionState::Revoked | CoarsePermissionState::SettingsOnlyDisabled => {}
            CoarsePermissionState::AskOnFirstUse => {
                let prompt_session = app_policy::coarse_prompt_session(uid, app_id, perm);
                let rep = perm.representative_cap();
                if crate::approvals::has_approved_grant_for_owner(&prompt_session, &rep, Some(uid))
                    .unwrap_or(false)
                    || crate::approvals::has_approved_grant_for_owner(
                        &delegation.grant_session,
                        &rep,
                        Some(uid),
                    )
                    .unwrap_or(false)
                {
                    let _ = crate::approvals::consume_app_grant_set_once_for_owner(
                        &prompt_session,
                        std::slice::from_ref(&rep),
                        &[],
                        Some(uid),
                    );
                    let _ = app_policy::set_coarse_permission(uid, app_id, perm, true);
                    granted_perms.push(perm);
                } else {
                    needs_prompt.push(perm);
                }
            }
        }
    }

    if !needs_prompt.is_empty() {
        let pending = crate::approvals::list_pending_for_owner(Some(uid));
        let mut ids = Vec::with_capacity(needs_prompt.len());
        let mut failures = Vec::new();
        for &perm in &needs_prompt {
            let prompt_session = app_policy::coarse_prompt_session(uid, app_id, perm);
            let rep = perm.representative_cap();
            let existing = pending.iter().find(|request| {
                request.session == prompt_session
                    && request.verb == rep.verb.as_str()
                    && request.scope == rep.scope
            });
            let submitted = match existing {
                Some(request) => Ok(request.id.clone()),
                None => crate::approvals::submit_owned(
                    rep.verb,
                    rep.scope,
                    prompt_session,
                    format!(
                        "{app_name} would like to access {} ({}).",
                        perm.label(),
                        perm.description()
                    ),
                    Some(delegation.requester.clone()),
                    Some(uid),
                ),
            };
            match submitted {
                Ok(id) => ids.push(id),
                Err(error) => failures.push(error),
            }
        }
        let summary = needs_prompt
            .iter()
            .map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if !failures.is_empty() {
            return Err(format!(
                "App `{app_id}` requires permission ({summary}); could not create approval request: {}",
                failures.join("; ")
            )
            .into());
        }
        return Err(BrokerError::authorization_required(
            format!("App `{app_id}` requires permission ({summary}); awaiting approval"),
            json!({
                "status": "approval_required",
                "approval_requests": ids,
                "permissions": needs_prompt,
            }),
        )
        .classified("approval_required"));
    }

    let expanded = app.manifest.expand_coarse_caps(home, &granted_perms);
    let (caps, dropped) = ceiling.clamp(&expanded);
    record_ceiling_drop(ceiling, app_id, "authorize_coarse_app_permissions", &dropped);
    Ok(caps)
}

/// Settle a complete plan against the approvals store.
///
/// Every capability the launcher cannot delegate must already be
/// approved for this exact launcher identity, verb and canonical scope,
/// and the whole set is retired together. A launch that is short even
/// one approval consumes nothing and files a deduplicated pending
/// request for each missing capability, returning their ids so the same
/// launcher process can wait for the decisions and retry.
fn authorize_plan(
    delegation: &Delegation,
    plan: LaunchPlan,
    ceiling: &Ceiling,
    app_id: &str,
) -> Result<CapSet, BrokerError> {
    // Clamp before the approvals store is touched. A capability outside
    // the package's ceiling can never be granted, so asking the user to
    // approve it — or worse, *consuming* an approval they granted for
    // some other launch — would be a prompt for nothing. Both halves of
    // the plan are filtered, so `missing` cannot resurrect a dropped
    // capability through consent.
    let (caps, dropped_caps) = ceiling.clamp(&plan.caps);
    let (mut missing, dropped_missing) = ceiling.clamp_vec(&plan.missing);
    let mut dropped = dropped_caps;
    dropped.extend(dropped_missing);
    record_ceiling_drop(ceiling, app_id, "authorize_plan", &dropped);
    crate::approvals::app_policy::require(delegation.uid, app_id, &caps)?;
    if let Some(workspace) = &delegation.workspace {
        workspace.check(&caps.iter().cloned().collect::<Vec<_>>()).map_err(BrokerError::authorization)?;
    }

    let exact = match &delegation.activity {
        Some(boundary) => boundary
            .approval_needs(&caps)
            .map_err(BrokerError::authorization)?,
        None => Vec::new(),
    };
    for cap in &exact {
        if !missing.contains(cap) {
            missing.push(cap.clone());
        }
    }
    if super::authority::is_official_app_id(app_id) {
        return Ok(caps);
    }
    // A third-party App never inherits a system permission from its
    // launcher: an administrator approves each use.
    let administrator: Vec<Cap> = caps
        .iter()
        .filter(|cap| ceiling.requires_administrator(cap))
        .cloned()
        .collect();
    missing.retain(|cap| !administrator.contains(cap));
    if missing.is_empty() && administrator.is_empty() {
        return Ok(caps);
    }
    match crate::approvals::consume_app_grant_set_once_for_owner(
        &delegation.grant_session,
        &missing,
        &administrator,
        Some(delegation.uid),
    ) {
        Ok(true) => Ok(caps),
        Ok(false) => Err(request_approvals(
            delegation,
            &missing,
            &administrator,
            plan.app_name.as_deref().filter(|name| !name.is_empty()).unwrap_or(app_id),
        )),
        Err(error) => Err(format!("could not settle approved permission grants: {error}").into()),
    }
}

/// File (or reuse) one pending request per missing capability and tell
/// the launcher which decisions it is waiting on. A third-party App's
/// system permissions are filed for administrator approval.
///
/// The returned ids are not authority: a sibling that reads them still
/// cannot make the daemon derive this launcher's identity, and the
/// grants are matched on that identity plus the exact verb and scope.
fn request_approvals(
    delegation: &Delegation,
    missing: &[Cap],
    administrator: &[Cap],
    app_name: &str,
) -> BrokerError {
    let pending = crate::approvals::list_pending_for_owner(Some(delegation.uid));
    let elevated = crate::approvals::administrator_session(&delegation.grant_session);
    let mut ids = Vec::with_capacity(missing.len() + administrator.len());
    let mut failures = Vec::new();
    let requests = missing
        .iter()
        .map(|cap| (&delegation.grant_session, cap))
        .chain(administrator.iter().map(|cap| (&elevated, cap)));
    for (session, cap) in requests {
        // A capability the user already approved is settled at retry
        // time; asking again would queue a second prompt for the same
        // decision.
        match crate::approvals::has_approved_grant_for_owner(
            session,
            cap,
            Some(delegation.uid),
        ) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(error) => {
                failures.push(error);
                continue;
            }
        }
        let existing = pending.iter().find(|request| {
            request.session == *session
                && request.verb == cap.verb.as_str()
                && request.scope == cap.scope
        });
        let submitted = match existing {
            Some(request) => Ok(request.id.clone()),
            None => crate::approvals::submit_owned(
                cap.verb,
                cap.scope.clone(),
                session.clone(),
                format!("{app_name} needs this permission to continue."),
                Some(delegation.requester.clone()),
                Some(delegation.uid),
            ),
        };
        match submitted {
            Ok(id) => ids.push(id),
            Err(error) => failures.push(error),
        }
    }

    let summary = missing
        .iter()
        .chain(administrator)
        .map(|cap| format!("{}:{}", cap.verb.as_str(), cap.scope))
        .collect::<Vec<_>>()
        .join(", ");
    if !failures.is_empty() {
        return format!(
            "launcher cannot delegate {summary}; could not create an approval request: {}",
            failures.join("; ")
        )
        .into();
    }
    BrokerError::authorization_required(
        format!("launcher cannot delegate {summary}; awaiting approval"),
        json!({
            "status": "approval_required",
            "approval_requests": ids,
        }),
    )
    .classified("approval_required")
}

/// Resolve a manifest wildcard need against the launcher's own scopes.
///
/// A `wild` need is a request to act on "everything of this kind", and
/// the only safe reading is "everything the launcher itself may reach".
/// Inheriting an untyped [`Scope::Wild`] would hand the App unbounded
/// authority over a real resource namespace, so that combination is
/// refused outright: the launching session has to hold a bounded scope
/// for the verb first. Verbs that carry no resource (`ui.notify`,
/// `time.delay`) and self-referential verbs have no narrower form, so
/// `Scope::Wild` remains their canonical scope.
fn inherited_wild_caps(verb: Verb, delegation: &Delegation) -> Result<Vec<Cap>, BrokerError> {
    let mut inherited = Vec::new();
    for cap in delegation.ceiling.iter().filter(|held| held.verb == verb) {
        if cap.scope.is_wildcard() && verb_addresses_a_resource(verb) {
            return Err(format!(
                "wildcard `{}` need cannot inherit unbounded authority; \
                 the launching session must hold a bounded {} scope",
                verb.as_str(),
                verb.as_str()
            )
            .into());
        }
        inherited.push(cap.clone());
    }
    if inherited.is_empty() {
        return Err(format!(
            "launcher holds no `{}` capability to delegate",
            verb.as_str()
        )
        .into());
    }
    Ok(inherited)
}

fn verb_addresses_a_resource(verb: Verb) -> bool {
    match crate::caps::lookup_meta(verb).map(|meta| meta.scope_kind) {
        Some(ScopeKind::Path) | Some(ScopeKind::Host) | Some(ScopeKind::Name) => true,
        Some(_) => false,
        // Unknown verbs are not in the catalog; fail closed.
        None => true,
    }
}

/// Capabilities for a desktop launch.
///
/// The launcher only gets to name the entry the manifest itself
/// declares — anything else is not a GUI launch and must go through the
/// operation path, where arguments are bound and authorized. A GUI
/// launch carries no operation arguments, so only manifest-fixed and
/// wildcard needs can be bound; argument-bound needs are left out.
fn gui_plan(
    app: &App,
    gui_entry: Option<&str>,
    exec: &str,
    delegation: &Delegation,
    ceiling: &Ceiling,
) -> Result<LaunchPlan, BrokerError> {
    let selected = app.manifest.gui_entry(gui_entry)?;
    if selected.exec != exec {
        return Err(format!(
            "App `{}` declares desktop entrypoint `{}`, not `{exec}`",
            app.manifest.id, selected.exec
        )
        .into());
    }

    let mut plan = LaunchPlan::default();
    let mut refused_wild = Vec::new();
    let model_config = OnceLock::new();
    for need in selected.launch_needs() {
        match &need.scope {
            ScopeBinding::OwnerPath { path } => {
                let scope = crate::caps::manifest::resolve_owner_path(need.verb, path, &delegation.paths)?;
                plan.require(Cap::new(need.verb, scope), delegation);
            }
            ScopeBinding::Fixed { .. } if crate::caps::manifest::requests_configured_ai(&need.scope) => {
                plan.require(delegation.configured_model_cap(need.verb, &model_config)?, delegation);
            }
            ScopeBinding::Fixed { scope } => {
                plan.require(Cap::new(need.verb, scope.clone()), delegation);
            }
            // Same rule as the operation path: unsigned content never
            // borrows the launcher's reach over a resource namespace,
            // whichever surface asked for it.
            ScopeBinding::Wild if !ceiling.allows_wild_binding(need.verb) => {
                refused_wild.push(Cap::new(need.verb, Scope::Wild));
            }
            ScopeBinding::Wild => {
                plan.inherit(inherited_wild_caps(need.verb, delegation)?);
            }
            ScopeBinding::FromArg { .. }
            | ScopeBinding::FromArgMap { .. }
            | ScopeBinding::FromArgOrWild { .. } => {}
        }
    }
    record_ceiling_drop(ceiling, &app.manifest.id, "wild_binding", &refused_wild);
    Ok(plan)
}

#[derive(Default)]
struct OptionalGuiAuthorization {
    ungranted: Vec<usize>,
    approval_expiry: Option<u64>,
}

/// Optional startup features never enter the mandatory approval plan. Every
/// accepted cap still passes package, App, Activity, Workspace and resource
/// policy before using existing parent authority or spending a reusable grant.
#[allow(clippy::too_many_arguments)]
fn authorize_optional_gui_needs(
    app: &App,
    gui_entry: Option<&str>,
    delegation: &Delegation,
    ceiling: &Ceiling,
    granted: &mut CapSet,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    desktop_shell: bool,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    owner_settings: bool,
    defaults: Option<&super::preinstalled::Defaults>,
    apply_saved: bool,
    policy: &crate::approvals::app_policy::InstalledPolicy,
) -> OptionalGuiAuthorization {
    let mut result = OptionalGuiAuthorization::default();
    let selected = match app.manifest.gui_entry(gui_entry) {
        Ok(selected) => selected,
        Err(_) => return result,
    };
    if owner_settings || desktop_shell || super::authority::is_official_app_id(&app.manifest.id) {
        for need in &selected.optional_needs {
            match &need.scope {
                ScopeBinding::Fixed { scope } => {
                    granted.insert(Cap::new(need.verb, scope.clone()));
                }
                ScopeBinding::OwnerPath { path }
                    if !(path == "**"
                        && matches!(
                            need.verb,
                            Verb::FS_READ
                                | Verb::FS_WRITE
                                | Verb::FS_DELETE
                                | Verb::FS_WATCH
                                | Verb::FS_EXEC
                        )) =>
                {
                    if let Ok(scope) = crate::caps::manifest::resolve_owner_path(
                        need.verb,
                        path,
                        &delegation.paths,
                    ) {
                        granted.insert(Cap::new(need.verb, scope));
                    }
                }
                ScopeBinding::Wild => {
                    granted.insert(Cap::new(need.verb, Scope::Wild));
                }
                _ => {}
            }
        }
        return result;
    }
    let installed_ai = if apply_saved && selected.optional_needs.iter().any(|need|
        crate::caps::manifest::requests_configured_ai(&need.scope))
    {
        let verified = app.require_verified().and_then(|package|
            crate::ai::consent::gui_ai_for_owner(delegation.uid, package, &app.manifest));
        match verified {
            Ok(choices) => choices,
            Err(error) => {
                tracing::warn!(app = %app.manifest.id, %error, "optional installed AI consent is unavailable");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    for (index, need) in selected.optional_needs.iter().enumerate() {
        let install_ai = crate::caps::manifest::requests_configured_ai(&need.scope);
        let owner_scope = match &need.scope {
            ScopeBinding::OwnerPath { path } if selected.optional_need_is_bound(need) =>
                crate::caps::manifest::resolve_owner_path(need.verb, path, &delegation.paths).ok(),
            _ => None,
        };
        let requested = if !selected.optional_need_is_bound(need) {
            None
        } else if install_ai {
            installed_ai.iter().find(|choice| choice.enabled && choice.cap.verb == need.verb)
                .map(|choice| vec![choice.cap.clone()])
        } else {
            match &need.scope {
                ScopeBinding::Fixed { scope } => Some(vec![Cap::new(need.verb, scope.clone())]),
                ScopeBinding::OwnerPath { .. } => owner_scope.clone().map(|scope| {
                    let mut requested = vec![Cap::new(need.verb, scope.clone())];
                    requested.extend(delegation.ceiling.iter().filter(|held|
                        held.verb==need.verb && held.scope!=scope && scope.covers(&held.scope)).cloned());
                    requested
                }),
                ScopeBinding::Wild if ceiling.allows_wild_binding(need.verb) => {
                    inherited_wild_caps(need.verb, delegation).ok()
                }
                _ => None,
            }
        };
        let Some(requested) = requested else {
            result.ungranted.push(index);
            continue;
        };
        let mut complete = !requested.is_empty();
        for cap in requested {
            let cap = match crate::approvals::canonical_capability(cap.verb, cap.scope) {
                Ok((cap, _)) => cap,
                Err(_) => { complete = false; continue; }
            };
            #[cfg(target_os = "linux")]
            if desktop_shell && !gui::desktop_shell_optional_cap(&cap) {
                complete = false;
                continue;
            }
            if owner_scope.as_ref().is_some_and(|scope| !scope.covers(&cap.scope)) {
                complete = false;
                continue;
            }
            if granted.covers(&cap) {
                continue;
            }
            let caps = CapSet::from_caps([cap.clone()]);
            let mut prospective = granted.clone();
            prospective.insert(cap.clone());
            let allowed = ceiling.clamp(&caps).0.covers(&cap)
                && !ceiling.requires_administrator(&cap)
                && !policy.denies(&cap)
                && crate::approvals::app_policy::require(delegation.uid, &app.manifest.id, &caps).is_ok()
                && delegation.activity.as_ref().is_none_or(|boundary|
                    boundary.approval_needs(&caps).is_ok_and(|needs| needs.is_empty()))
                && delegation.workspace.as_ref().is_none_or(|workspace| workspace.check(std::slice::from_ref(&cap)).is_ok())
                && crate::paths::RoutedPathContext::for_owner(delegation.uid, delegation.paths.home.clone()).scope_sync(||
                    super::gui::validate_optional_mounts(app, gui_entry, &delegation.paths.home, &prospective).is_ok());
            if !allowed {
                complete = false;
                continue;
            }
            #[cfg(target_os = "linux")]
            let system_default = desktop_shell || (owner_settings && gui::owner_settings_cap(&cap));
            #[cfg(not(target_os = "linux"))]
            let system_default = false;
            if install_ai || system_default || defaults.is_some_and(|defaults| defaults.allows(&cap, &delegation.paths.home))
                || (apply_saved && policy.allows(&cap)) || delegation.ceiling.covers(&cap)
            {
                granted.insert(cap);
                continue;
            }
            if owner_scope.as_ref().is_some_and(|scope| *scope!=cap.scope) {
                complete = false;
                continue;
            }
            match crate::approvals::redeem_reusable_gui_grant_for_owner(
                &delegation.grant_session, &cap, delegation.uid,
            ) {
                Ok(Some(approval)) => {
                    result.approval_expiry = Some(result.approval_expiry
                        .map_or(approval.expires_at, |expiry| expiry.min(approval.expires_at)));
                    granted.insert(cap);
                }
                Ok(None) | Err(_) => complete = false,
            }
        }
        if !complete {
            result.ungranted.push(index);
        }
    }
    result
}

async fn install_session(
    uid: u32,
    home: std::path::PathBuf,
    info: SessionInfo,
) -> Result<std::path::PathBuf, String> {
    crate::paths::with_user_override(uid, home, async move {
        crate::proc::register_session(info)?;
        Ok::<_, String>(crate::paths::proc_data_dir())
    })
    .await
}

async fn install_authorized_session(
    uid: u32,
    home: std::path::PathBuf,
    info: SessionInfo,
    launcher: &LauncherAuthority,
    ceiling: Option<&Ceiling>,
) -> Result<(std::path::PathBuf, String), String> {
    let session_id = info.session_id.clone();
    let app_id = info.app_id.clone();
    let caps = info
        .caps
        .as_ref()
        .ok_or_else(|| "App registration has no capability plan".to_string())?
        .clone();
    let proc_dir = install_session(uid, home, info).await?;
    match issue_launch_grant(
        &session_id,
        app_id.as_deref(),
        uid,
        launcher,
        &caps,
        ceiling,
    ) {
        Ok(handle) => Ok((proc_dir, handle)),
        Err(error) => {
            crate::proc::try_deregister_session_for_owner(&session_id, uid).map_err(|cleanup| {
                format!("{error}; could not remove the refused App registration: {cleanup}")
            })?;
            Err(error)
        }
    }
}

// ---------------------------------------------------------------------------
// Launch grants
// ---------------------------------------------------------------------------

/// Mint the launch grant for a freshly registered session.
///
/// The grant is the authority; the handle returned here is only a
/// reference to it. It is bound to the exact launcher process — uid,
/// pid, start time and cgroup — so a same-uid sibling that obtained the
/// characters cannot bind, re-scope or drop the session, and a pid
/// recycled after the launcher exits resolves to nothing.
fn issue_launch_grant(
    session_id: &str,
    app_id: Option<&str>,
    uid: u32,
    launcher: &LauncherAuthority,
    caps: &CapSet,
    ceiling: Option<&Ceiling>,
) -> Result<String, String> {
    issue_launch_grant_with_gui(session_id, app_id, uid, launcher, caps, ceiling, false)
}

fn issue_launch_grant_with_gui(
    session_id: &str,
    app_id: Option<&str>,
    uid: u32,
    launcher: &LauncherAuthority,
    caps: &CapSet,
    ceiling: Option<&Ceiling>,
    gui: bool,
) -> Result<String, String> {
    let principal = authority::Principal::of_process(uid, launcher.pid)
        .ok_or_else(|| "cannot bind an App launch to an unverifiable process".to_string())?;
    if principal.start_time_ticks != launcher.start_time_ticks {
        return Err("App launcher process identity changed during registration".to_string());
    }
    let activity = launcher
        .activity
        .as_ref()
        .map(|boundary| boundary.binding_for_authorized(caps))
        .transpose()?;
    let mut audiences = vec![
        authority::Audience::AppLaunch,
        authority::Audience::SystemService,
        authority::Audience::Credential,
        authority::Audience::AppRelay,
    ];
    if gui {
        audiences.push(authority::Audience::GuiResource);
    }
    let (handle, view) = authority::authority()
        .issue(authority::Issuance {
            issuer: authority::Issuer::AppSessionAuthority,
            principal,
            binding: authority::Binding::Process,
            subject: authority::Subject::session(session_id)
                .with_app(app_id.map(ToOwned::to_owned))
                .with_activity(activity)
                .with_workspace(launcher.workspace.clone()),
            // The launch grant is the parent of the session grant and
            // of the launcher's relay grant, so it has to carry every
            // audience either will need; `bind` narrows the session
            // grant to the provider audiences, the relay grant to
            // relay authority alone, and both drop launch authority.
            //
            // Filtered through the package's ceiling, so a
            // developer-trusted App's launch grant carries `AppLaunch`
            // alone and no attenuation of it can produce a relay,
            // system-service or credential grant — attenuation may only
            // narrow.
            audience: permitted_audiences(ceiling, &audiences),
            caps: caps.clone(),
            lifetime: LAUNCH_GRANT_TTL,
            uses: authority::Uses::Unbounded,
            index_session: false,
        })
        .map_err(|error| error.to_string())?;
    authority::audit::record_issued(&view, None);
    Ok(handle.into_wire())
}

/// Derive the session grant a bound App runs under.
///
/// Strictly narrower than the launch grant it comes from: launch
/// authority is dropped, the binding moves from the launcher to the App
/// process tree, and the expiry can only move earlier. It claims the
/// session index, and the store refuses a second claim, so `bind` is
/// one-shot even under two concurrent callers.
fn issue_session_grant(
    launch_handle: &str,
    session_id: &str,
    app_id: Option<&str>,
    uid: u32,
    child_pid: u32,
    caps: &CapSet,
    ceiling: Option<&Ceiling>,
) -> Result<(), String> {
    issue_session_grant_with_gui(
        launch_handle,
        session_id,
        app_id,
        uid,
        child_pid,
        caps,
        ceiling,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn issue_session_grant_with_gui(
    launch_handle: &str,
    session_id: &str,
    app_id: Option<&str>,
    uid: u32,
    child_pid: u32,
    caps: &CapSet,
    ceiling: Option<&Ceiling>,
    gui: bool,
) -> Result<(), String> {
    let principal = authority::Principal::of_process(uid, child_pid)
        .ok_or_else(|| format!("App process {child_pid} could not be identified"))?;
    let mut audiences = vec![
        authority::Audience::SystemService,
        authority::Audience::Credential,
    ];
    if gui {
        audiences.push(authority::Audience::GuiResource);
    }
    let (_handle, view) = authority::authority()
        .attenuate(
            launch_handle,
            authority::Attenuation {
                issuer: authority::Issuer::AppSessionAuthority,
                principal,
                binding: authority::Binding::ProcessTree,
                subject: authority::Subject::session(session_id)
                    .with_app(app_id.map(ToOwned::to_owned)),
                audience: permitted_audiences(ceiling, &audiences),
                caps: caps.clone(),
                lifetime: SESSION_GRANT_TTL,
                uses: authority::Uses::Unbounded,
                index_session: true,
            },
        )
        .map_err(|error| error.to_string())?;
    authority::audit::record_issued(&view, None);
    Ok(())
}

pub async fn check_live(
    params: Value,
    client: &ClientIdentity,
    relay_grant: &authority::Decision,
) -> Result<Value, BrokerError> {
    let session_id = required_string(&params, "session_id")?;
    if relay_grant.session_id() != Some(session_id.as_str()) {
        return Err(BrokerError::authorization(
            "relay handle does not cover this App session",
        ));
    }
    assert_relay_package_live(client, &session_id)
        .await
        .map_err(BrokerError::authorization)?;
    Ok(json!({"live": true}))
}

/// Mint the launcher's right to relay for one App session.
///
/// The grant carries an empty capability set on purpose: it authorizes
/// *presenting* the session grant, never any effect. It is bound
/// `Process`-tight to the launcher, so a same-uid sibling, a process
/// that received the handle over a socket, or the sandboxed worker
/// itself cannot use it; it is derived from the launch grant, so
/// `deregister` revokes it with everything else; and its audience is
/// only [`authority::Audience::AppRelay`], so it can reach nothing
/// directly.
/// Relay one App-session system-service call for a sandboxed worker.
///
/// A worker runs inside a mount and pid namespace with no route to the
/// real broker socket. Its launcher holds the relay grant this route is
/// addressed by, and forwards exactly one inner call at a time.
///
/// The relay is plumbing, not policy. It decides only *which* routes
/// may be relayed at all; every question about whether this session may
/// take this action against this resource is answered by the inner
/// route's own typed decode, its authority decision and the exact
/// capability its provider spends — all against the live session grant,
/// so a transient capability set for one MCP call is honoured while it
/// is set and gone the moment it is cleared.
pub async fn relay(
    state: &DaemonState,
    params: Value,
    client: &ClientIdentity,
    relay_grant: &authority::Decision,
) -> Result<Value, BrokerError> {
    let session_id = required_string(&params, "session_id")?;
    let handle = required_string(&params, "handle")?;
    // The middleware resolved the handle against this process. What is
    // left is the route's own contract: the grant names *this* session.
    if relay_grant.session_id() != Some(session_id.as_str()) {
        return Err(BrokerError::authorization(
            "relay handle does not cover this App session",
        ));
    }
    // Before the grant is resolved, before the body is decoded and
    // before any provider spends a capability: is the package behind
    // this session still trusted?
    //
    // A relay is the one route where a sandboxed worker reaches a
    // privileged provider, and the session grant it rides on lives for
    // `SESSION_GRANT_TTL`. Waiting for that to expire would leave a
    // revoked package driving `system.*` routes for minutes. The
    // package reference comes from the owner's root-owned runtime
    // record, not from the request.
    assert_relay_package_live(client, &session_id).await?;

    let command = required_string(&params, "command")?;
    let inner =
        Command::parse(&command).ok_or_else(|| format!("unknown relay route `{command}`"))?;
    let route = relayable_route(inner)?;
    let _file_transition = if route.authority.audience == authority::Audience::AppFile {
        use crate::extension_host::protocol::HostPurpose;
        if !client.extension_host.as_ref().is_some_and(|host| {
            host.purpose == HostPurpose::AppService
                && client.uid == Some(host.owner_uid)
                && client.execution_uid == Some(host.extension_uid)
                && client.pid == Some(host.host_pid)
                && client.start_time_ticks == host.host_start_time_ticks
        }) {
            return Err(BrokerError::authorization(
                "brokered file calls require the private App service host",
            ));
        }
        Some(session_lock(&session_id).lock_owned().await)
    } else {
        None
    };

    // Replace the child's claimed session with the one the relay grant names.
    let mut inner_params = params
        .get("params")
        .cloned()
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    let Some(object) = inner_params.as_object_mut() else {
        return Err(BrokerError::execution(
            "relayed parameters must be an object",
        ));
    };
    object.insert("session".to_string(), Value::String(session_id.clone()));
    let inner_params = (route.decode)(inner_params)
        .map_err(|_| format!("relayed route `{}` refused its parameters", route.name))?;

    let decision = authority::authorize_relayed(
        &handle,
        &session_id,
        route.name,
        &route.authority,
        &inner_params,
        client,
    )
    .await
    .map_err(|_| {
        BrokerError::authorization(format!("relayed route `{}` was not authorized", route.name))
    })?;

    let call = RouteCall {
        state,
        client,
        params: inner_params,
        authority: decision.as_ref(),
    };
    let outcome = (route.handler)(call).await;
    // The same obligation the server enforces for a direct call: a
    // route that derives its own capability and answered without
    // spending one has authorized nothing, so nothing is released.
    if !authority::obligation_met(decision.as_ref())
        && !super::ai::may_return_without_spend(route.name, &outcome)
    {
        tracing::error!(
            route = route.name,
            "relayed route answered without exercising its capability requirement"
        );
        // Still refuse the response, but an unknown effect cannot be
        // downgraded to an ordinary failure merely because a provider also
        // violated its authority obligation.
        return Err(unexercised_relay_error(outcome));
    }
    // Keep typed outcomes all the way to the outer route's journal bracket.
    // In particular, flattening Indeterminate here would retire an unknown
    // mutation as failed when server.rs calls journal::finish.
    let result = outcome?;
    Ok(json!({ "command": route.name, "result": result }))
}

fn unexercised_relay_error(outcome: Result<Value, BrokerError>) -> BrokerError {
    match outcome {
        Err(error) if error.kind == BrokerErrorKind::Indeterminate => error,
        Err(error) if error.kind == BrokerErrorKind::Unauthorized =>
            BrokerError::authorization("relayed route was not authorized"),
        _ => BrokerError::execution("relayed route did not exercise its authority"),
    }
}

/// Re-check the package behind an App session before relaying for it.
///
/// The runtime record is read under the *owner's* path view, which
/// resolves to `/run/yuos/caps/<uid>` — root-owned, so the session
/// cannot rewrite its own provenance. The trust store is re-resolved
/// rather than reused: the resolver re-stats the durable generation and
/// rebuilds when it moved, so a revocation written by another process
/// is visible on this very call with no notification or restart.
///
/// A failure is terminal for the session, not just for the call. Both
/// the session grant and every grant derived from the launch are
/// revoked, so the next relay finds nothing to present and the App's
/// own `caps::require` denies too; the instance is marked so the
/// lifecycle pass stops the process itself.
async fn assert_relay_package_live(
    client: &ClientIdentity,
    session_id: &str,
) -> Result<(), String> {
    let uid = client.require_uid()?;
    let home = client.require_home_dir()?;
    let _ = home;
    // The owner uid comes from the peer's kernel credentials, and the
    // record is addressed by it directly — not by whatever
    // `proc_data_dir()` would resolve to inside a path override. A
    // relay grant names an App session, so a missing or unreadable
    // record is a denial rather than "not an extension".
    let verdict = super::trust_withdrawal::check_session(uid, session_id)
        .and_then(|_| crate::provenance::runtime::assert_live_instance_now(uid, session_id));
    let Err(reason) = verdict else {
        return Ok(());
    };
    authority::authority().revoke_session(session_id);
    super::authority::audit::record_revoked("app-session-revoked-package", Some(session_id), 1);
    crate::provenance::audit(
        "provenance.revoked_instance_denied",
        json!({
            "session": session_id,
            "surface": "app-session-relay",
            "reason": reason,
        }),
    );
    Err(format!(
        "the package backing this App session is no longer trusted: {reason}"
    ))
}

/// Which routes a relay may reach.
///
/// Only a `Session`-subject system-service route: the exact shape whose
/// authority *is* the App session grant. Everything else — root access,
/// peer-scoped, peer-session, handle-addressed, the consent surface,
/// session and identity control, the scheduler, the journal, and the
/// relay route itself — is refused here and refused again by
/// [`authority::authorize_relayed`].
fn relayable_route(command: Command) -> Result<&'static Route, String> {
    let route = command.route();
    let refuse = |reason: &str| Err(format!("route `{}` {reason}", route.name));
    if command == Command::AppSessionRelay {
        return refuse("cannot be relayed through itself");
    }
    if route.access != Access::User {
        return refuse("is not reachable by an unprivileged session");
    }
    if route.authority.subject != authority::SubjectSource::Session {
        return refuse("is not addressed by an App session");
    }
    if !matches!(
        route.authority.audience,
        authority::Audience::SystemService | authority::Audience::AppFile
    ) {
        return refuse("is outside the system-service audience a relay may reach");
    }
    Ok(route)
}

fn issue_relay_grant(
    launch_handle: &str,
    session_id: &str,
    app_id: Option<&str>,
    uid: u32,
    launcher_pid: u32,
) -> Result<String, String> {
    let request = relay_attenuation(session_id, app_id, uid, launcher_pid, SESSION_GRANT_TTL)?;
    let (handle, view) = authority::authority()
        .attenuate(launch_handle, request)
        .map_err(|error| error.to_string())?;
    authority::audit::record_issued(&view, None);
    Ok(handle.into_wire())
}

/// Mint target authority for one authenticated App MCP call.
///
/// The grant is rooted at the daemon because the exact target capabilities
/// may have been approved for this call rather than delegated as standing
/// caller authority.
fn issue_gateway_target_grant(
    session_id: &str,
    app_id: &str,
    uid: u32,
    child_pid: u32,
    caps: &CapSet,
    call: (String, crate::agent::tools::app_gateway::McpCallContext),
    ceiling: Option<&Ceiling>,
    activity: Option<&crate::caps::activity_boundary::PolicyBinding>,
    brokered_file: Option<super::brokered_file::Access>,
) -> Result<(), String> {
    let (tool, context) = call;
    if let Some(activity) = activity {
        if activity.owner_uid != uid {
            return Err("App target grant has a different Activity owner".to_string());
        }
        activity.check()?;
    }
    authority::revoke_indexed_session(session_id);
    let remaining = context.remaining(TARGET_CALL_GRANT_TTL)?;
    let principal = authority::Principal::of_process(uid, child_pid)
        .ok_or_else(|| format!("App process {child_pid} could not be identified"))?;
    let mut subject = authority::Subject::session(session_id)
        .with_app(Some(app_id.to_string()))
        .with_task(context.task_id.clone())
        .with_activity(activity.cloned());
    subject.app_tool = Some(tool);
    let mut audiences = vec![
        authority::Audience::SystemService,
        authority::Audience::Credential,
    ];
    if let Some(file) = brokered_file {
        let required = CapSet::from_caps(file.caps(file.writable()));
        if let Some(ceiling) = ceiling {
            let (_, dropped) = ceiling.clamp(&required);
            if !dropped.is_empty()
                || !ceiling.allows_audience(audience_facet(authority::Audience::AppFile))
            {
                return Err("App ceiling no longer allows brokered file access".into());
            }
        } else {
            return Err("brokered file access needs a current App ceiling".into());
        }
        crate::approvals::app_policy::require(uid, app_id, &required)?;
        subject.brokered_file = Some(super::brokered_file::Lease::new(file));
        audiences.push(authority::Audience::AppFile);
    }
    let (_handle, view) = authority::authority()
        .issue(authority::Issuance {
            issuer: authority::Issuer::AppGateway,
            principal,
            binding: authority::Binding::ProcessTree,
            subject,
            audience: permitted_audiences(ceiling, &audiences),
            caps: caps.clone(),
            lifetime: remaining,
            uses: authority::Uses::Unbounded,
            index_session: true,
        })
        .map_err(|error| error.to_string())?;
    authority::audit::record_issued(&view, None);
    Ok(())
}

fn relay_attenuation(
    session_id: &str,
    app_id: Option<&str>,
    uid: u32,
    launcher_pid: u32,
    lifetime: Duration,
) -> Result<authority::Attenuation, String> {
    let principal = authority::Principal::of_process(uid, launcher_pid)
        .ok_or_else(|| format!("App launcher {launcher_pid} could not be identified"))?;
    Ok(authority::Attenuation {
        issuer: authority::Issuer::AppSessionAuthority,
        principal,
        binding: authority::Binding::Process,
        subject: authority::Subject::session(session_id).with_app(app_id.map(ToOwned::to_owned)),
        audience: authority::AudienceSet::of(&[authority::Audience::AppRelay]),
        caps: CapSet::new(),
        lifetime,
        uses: authority::Uses::Unbounded,
        index_session: false,
    })
}

/// Re-derive the session grant after a transient capability change.
///
/// An MCP session tool call widens what the App may do for exactly one
/// call, so the old session grant is revoked and a new one derived from
/// the same launch grant with the new set. Deriving rather than editing
/// keeps the attenuation check on the path: the transient set still has
/// to sit inside what the launcher could delegate.
///
/// `child_pid` is passed in rather than looked up, because the only
/// correct place to read the routed registry is under the owner's own
/// path view, and the caller already holds that row.
fn reissue_session_grant(
    launch_handle: &str,
    session_id: &str,
    app_id: Option<&str>,
    uid: u32,
    child_pid: u32,
    caps: &CapSet,
    ceiling: Option<&Ceiling>,
) -> Result<(), String> {
    authority::revoke_indexed_session(session_id);
    issue_session_grant(
        launch_handle,
        session_id,
        app_id,
        uid,
        child_pid,
        caps,
        ceiling,
    )
}

// ---------------------------------------------------------------------------
// Request parsing and process inspection
// ---------------------------------------------------------------------------

fn launch_kind(params: &Value) -> Result<LaunchKind, String> {
    match params.get("kind").and_then(Value::as_str) {
        Some("operation") => Ok(LaunchKind::Operation),
        Some("gui") => Ok(LaunchKind::Gui),
        Some("mcp") => Ok(LaunchKind::Mcp),
        Some(other) => Err(format!("unknown App launch kind `{other}`")),
        None => Err("kind is required".to_string()),
    }
}

fn string_array(params: &Value, key: &str) -> Result<Vec<String>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(ToOwned::to_owned)
                    .ok_or_else(|| format!("{key} must contain only strings"))
            })
            .collect(),
        Some(_) => Err(format!("{key} must be an array")),
    }
}

#[cfg(target_os = "linux")]
fn process_parent_pid(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|line| {
        line.strip_prefix("PPid:")
            .and_then(|value| value.trim().parse::<u32>().ok())
    })
}

#[cfg(not(target_os = "linux"))]
fn process_parent_pid(_pid: u32) -> Option<u32> {
    None
}

fn required_string(params: &Value, key: &str) -> Result<String, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("{key} is required"))
}

fn required_u32(params: &Value, key: &str) -> Result<u32, String> {
    params
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| format!("{key} is required"))
}

#[cfg(target_os = "linux")]
fn process_no_new_privs(pid: u32) -> Option<bool> {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("NoNewPrivs:")
                    .and_then(|value| value.trim().parse::<u32>().ok())
            })
        })
        .map(|value| value != 0)
}

#[cfg(not(target_os = "linux"))]
fn process_no_new_privs(_pid: u32) -> Option<bool> {
    None
}

#[cfg(target_os = "linux")]
fn is_descendant_of(mut child: u32, ancestor: u32) -> bool {
    for _ in 0..64 {
        if child == ancestor {
            return true;
        }
        if child <= 1 {
            return false;
        }
        let Some(parent) = process_parent_pid(child) else {
            return false;
        };
        child = parent;
    }
    false
}

#[cfg(not(target_os = "linux"))]
fn is_descendant_of(_child: u32, _ancestor: u32) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn process_uid(pid: u32) -> Option<u32> {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("Uid:")
                .and_then(|value| value.split_whitespace().next())
                .and_then(|value| value.parse().ok())
        })
}

#[cfg(not(target_os = "linux"))]
fn process_uid(_pid: u32) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/app_sessions.rs"
    ));
}
