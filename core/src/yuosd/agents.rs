//! Broker side of multi-agent collaboration.
//!
//! A conversation the owner started is the root agent `/root` of a tree;
//! `spawn_agent` adds child conversations addressed by canonical task
//! paths (Codex MultiAgentV2). `yuosd` owns the tree registry, one durable
//! mailbox per agent, and wakeups: trigger mail for an idle agent starts
//! a turn, and every finished child turn mails its final answer to its
//! parent, so an idle parent is woken instead of waiting for the user.
//! External coding agents report the prompts delegated to them the same way.
//!
//! Layout under `<agent jobs>/agents/`:
//! - `trees/<root>/<child>.json` — a child agent's record;
//! - `index/<child>` — the root of a child's tree;
//! - `state/<session>.json` — last status and turn settings of an agent;
//! - `mail/<session>/<ms>-<uuid>.json` — one pending message per file.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent::service::{Job, JobStatus, Store};
use crate::agent::tools::agents::{
    self as model, AgentEntry, AgentMail, AgentPath, AgentReply, AgentRequest, AgentStatus,
    MailKind,
};
use crate::caps::CapSet;
use crate::i18n::tr;
use crate::notifications::{bounded_body, NotificationDraft, Severity};
use crate::session::{SessionClient, SessionSource};

use super::client_identity::ClientIdentity;
use super::wire::requests::{AgentExternalReport, ExternalReportKind};

/// Serialises tree changes and turn starts inside `yuosd`. Lock order is
/// always this mutex, then the job store's context admission lock.
static AGENTS: Mutex<()> = Mutex::new(());

const MAX_TAKE_ITEMS: usize = 16;
const MAX_TAKE_BYTES: usize = 256 * 1024;
const ERROR_NEXT_ACTION: &str = "This agent's turn failed. If you still need this agent, use \
the available collaboration tools to give it another task.";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    session_id: String,
    root: String,
    path: String,
    parent: String,
    owner_uid: u32,
    created_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Template {
    owner_uid: u32,
    local: bool,
    #[serde(default)]
    workspace: Option<String>,
    #[serde(default)]
    workspace_id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    max_turns: Option<u32>,
}

impl Template {
    fn from_job(job: &Job) -> Option<Self> {
        Some(Self {
            owner_uid: job.owner_uid.filter(|uid| *uid != 0)?,
            local: job.client.local,
            workspace: job.workspace.clone(),
            workspace_id: job.workspace_id.clone(),
            model: job.requested_model.clone(),
            reasoning_effort: job.requested_reasoning_effort.clone(),
            max_turns: job.max_turns,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct State {
    status: AgentStatus,
    template: Template,
    updated_at_ms: u64,
}

struct Registry {
    dir: PathBuf,
}

impl Registry {
    fn open(store: &Store) -> Self {
        Self {
            dir: store.root().join("agents"),
        }
    }

    fn record(&self, sid: &str) -> Option<Record> {
        let root = fs::read_to_string(self.dir.join("index").join(safe(sid)?)).ok()?;
        let root = safe(root.trim())?;
        read_json(
            &self
                .dir
                .join("trees")
                .join(root)
                .join(format!("{sid}.json")),
        )
    }

    fn tree(&self, root: &str) -> Vec<Record> {
        let Some(root) = safe(root) else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(self.dir.join("trees").join(root)) else {
            return Vec::new();
        };
        let mut records = entries
            .flatten()
            .filter_map(|entry| read_json::<Record>(&entry.path()))
            .collect::<Vec<_>>();
        records.sort_by_key(|record| record.created_at_ms);
        records
    }

    fn write_record(&self, record: &Record) -> io::Result<()> {
        let root = safe(&record.root).ok_or_else(invalid)?;
        let sid = safe(&record.session_id).ok_or_else(invalid)?;
        let tree = self.dir.join("trees").join(root);
        ensure_dir(&tree)?;
        write_json(&tree.join(format!("{sid}.json")), record)?;
        let index = self.dir.join("index");
        ensure_dir(&index)?;
        crate::agent::util::atomic_write_with_fsync(&index.join(sid), root.as_bytes())
    }

    fn state(&self, sid: &str) -> Option<State> {
        read_json(&self.dir.join("state").join(format!("{}.json", safe(sid)?)))
    }

    fn write_state(&self, sid: &str, state: &State) -> io::Result<()> {
        let dir = self.dir.join("state");
        ensure_dir(&dir)?;
        write_json(
            &dir.join(format!("{}.json", safe(sid).ok_or_else(invalid)?)),
            state,
        )
    }

    fn mail_dir(&self, sid: &str) -> Option<PathBuf> {
        Some(self.dir.join("mail").join(safe(sid)?))
    }

    fn deliver(&self, sid: &str, mail: &AgentMail) -> io::Result<()> {
        let dir = self.mail_dir(sid).ok_or_else(invalid)?;
        ensure_dir(&dir)?;
        write_json(
            &dir.join(format!("{:013}-{}.json", mail.created_at_ms, mail.id)),
            mail,
        )
    }

    fn pending(&self, sid: &str) -> io::Result<Vec<(PathBuf, AgentMail)>> {
        let Some(dir) = self.mail_dir(sid) else {
            return Err(invalid());
        };
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut paths = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                paths.push(path);
            }
        }
        paths.sort();
        paths
            .into_iter()
            .map(|path| {
                let raw = fs::read_to_string(&path)?;
                let mail = serde_json::from_str(&raw)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                Ok((path, mail))
            })
            .collect()
    }

    fn take(&self, sid: &str, task_id: &str) -> io::Result<Vec<AgentMail>> {
        let Some(dir) = self.mail_dir(sid) else {
            return Err(invalid());
        };
        let task_id = safe(task_id).ok_or_else(invalid)?;
        let lease_dir = dir.join("leased").join(task_id);
        ensure_dir(&lease_dir)?;
        let mut items = Vec::new();
        let mut bytes = 0usize;
        for entry in fs::read_dir(&lease_dir)? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let mail = read_json::<AgentMail>(&path)
                .ok_or_else(|| io::Error::other("leased agent mail is malformed"))?;
            if items.len() >= MAX_TAKE_ITEMS || bytes + mail.payload.len() > MAX_TAKE_BYTES {
                break;
            }
            bytes += mail.payload.len();
            items.push(mail);
        }
        for (path, mail) in self.pending(sid)? {
            if items.len() >= MAX_TAKE_ITEMS
                || (!items.is_empty() && bytes + mail.payload.len() > MAX_TAKE_BYTES)
            {
                break;
            }
            let Some(name) = path.file_name() else {
                continue;
            };
            fs::rename(&path, lease_dir.join(name))?;
            bytes += mail.payload.len();
            items.push(mail);
        }
        Ok(items)
    }

    fn acknowledge(&self, sid: &str, task_id: &str, ids: &[String]) -> io::Result<()> {
        let dir = self
            .mail_dir(sid)
            .ok_or_else(invalid)?
            .join("leased")
            .join(safe(task_id).ok_or_else(invalid)?);
        let wanted = ids.iter().collect::<std::collections::HashSet<_>>();
        for entry in match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        } {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let mail = read_json::<AgentMail>(&path)
                .ok_or_else(|| io::Error::other("leased agent mail is malformed"))?;
            if wanted.contains(&mail.id) {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    fn release(&self, sid: &str, task_id: &str) -> io::Result<()> {
        let Some(dir) = self.mail_dir(sid) else {
            return Err(invalid());
        };
        let lease_dir = dir.join("leased").join(safe(task_id).ok_or_else(invalid)?);
        let entries = match fs::read_dir(&lease_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let target = dir.join(entry.file_name());
            match fs::rename(entry.path(), target) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        match fs::remove_dir(&lease_dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

/// The calling agent's place in its tree.
struct Caller {
    session_id: String,
    root: String,
    path: AgentPath,
}

impl Caller {
    fn of(registry: &Registry, session_id: &str) -> Result<Self, String> {
        match registry.record(session_id) {
            Some(record) => Ok(Self {
                session_id: session_id.to_string(),
                path: AgentPath::parse(&record.path)?,
                root: record.root,
            }),
            None => Ok(Self {
                session_id: session_id.to_string(),
                root: session_id.to_string(),
                path: AgentPath::root(),
            }),
        }
    }

    fn resolve(&self, registry: &Registry, reference: &str) -> Result<(String, AgentPath), String> {
        let path = self.path.resolve(reference)?;
        if path.is_root() {
            return Ok((self.root.clone(), path));
        }
        registry
            .tree(&self.root)
            .into_iter()
            .find(|record| record.path == path.as_str())
            .map(|record| (record.session_id, path.clone()))
            .ok_or_else(|| format!("agent not found: {path}"))
    }
}

/// What the user said to each running task and it has not heard yet; `None` once it ends.
static SAID: std::sync::Mutex<Vec<(String, Option<Vec<String>>)>> = std::sync::Mutex::new(Vec::new());
const SAID_TASKS: usize = 64;

pub(crate) fn say(task: &str, text: String) -> bool {
    let mut said = SAID.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((_, texts)) = said.iter_mut().find(|(id, _)| id == task) {
        return texts.as_mut().map(|texts| texts.push(text)).is_some();
    }
    remember(&mut said, task, Some(vec![text]));
    true
}

fn heard(task: &str, closing: bool) -> Vec<String> {
    let mut said = SAID.lock().unwrap_or_else(|error| error.into_inner());
    let texts = said
        .iter_mut()
        .find(|(id, _)| id == task)
        .and_then(|(_, texts)| texts.as_mut())
        .map(std::mem::take)
        .unwrap_or_default();
    if closing && texts.is_empty() {
        said.retain(|(id, _)| id != task);
        remember(&mut said, task, None);
    }
    texts
}

fn remember(said: &mut Vec<(String, Option<Vec<String>>)>, task: &str, texts: Option<Vec<String>>) {
    if said.len() >= SAID_TASKS {
        said.remove(0);
    }
    said.push((task.to_owned(), texts));
}

/// Serve one collaboration request from a running task.
pub(crate) fn handle(store: &Store, job: &Job, caps: &CapSet, request: AgentRequest) -> AgentReply {
    dispatch(store, job, caps, request).unwrap_or_else(|message| AgentReply::Refused { message })
}

fn dispatch(
    store: &Store,
    job: &Job,
    caps: &CapSet,
    request: AgentRequest,
) -> Result<AgentReply, String> {
    if !job.can_use_agents() {
        return Err("this task cannot collaborate with other agents".into());
    }
    let session_id = job
        .session_id
        .as_deref()
        .ok_or("the task has no conversation")?;
    let registry = Registry::open(store);
    match request {
        AgentRequest::External { request } => {
            super::external_agents::handle(store, job, session_id, request)
                .map(|value| AgentReply::External { value })
        }
        AgentRequest::Peek => {
            let mut senders = Vec::new();
            for (_, mail) in registry
                .pending(session_id)
                .map_err(|error| format!("read pending agent mail: {error}"))?
            {
                if !senders.contains(&mail.sender) {
                    senders.push(mail.sender);
                }
            }
            Ok(AgentReply::Pending { senders })
        }
        AgentRequest::Take => {
            let _guard = AGENTS.lock().map_err(|_| "agent registry is unavailable")?;
            Ok(AgentReply::Mail {
                items: registry
                    .take(session_id, &job.id)
                    .map_err(|error| format!("lease pending agent mail: {error}"))?,
            })
        }
        AgentRequest::Heard { closing } => Ok(AgentReply::Heard {
            texts: heard(&job.id, closing),
        }),
        AgentRequest::Ack { ids } => {
            let _guard = AGENTS.lock().map_err(|_| "agent registry is unavailable")?;
            registry
                .acknowledge(session_id, &job.id, &ids)
                .map_err(|error| format!("acknowledge persisted agent mail: {error}"))?;
            Ok(AgentReply::Delivered {
                target: Caller::of(&registry, session_id)?.path.to_string(),
            })
        }
        AgentRequest::List { path_prefix } => {
            let caller = Caller::of(&registry, session_id)?;
            list(store, &registry, &caller, path_prefix.as_deref())
        }
        AgentRequest::Spawn {
            task_name,
            message,
            fork_context,
            model,
            reasoning_effort,
        } => spawn(
            store,
            &registry,
            job,
            caps,
            Spawn {
                task_name,
                message,
                fork_context,
                model,
                reasoning_effort,
            },
        ),
        AgentRequest::Send {
            target,
            message,
            trigger,
        } => send(store, &registry, session_id, &target, message, trigger),
        AgentRequest::Interrupt { target } => interrupt(store, &registry, job, session_id, &target),
    }
}

struct Spawn {
    task_name: String,
    message: String,
    fork_context: Option<String>,
    model: Option<String>,
    reasoning_effort: Option<String>,
}

fn spawn(
    store: &Store,
    registry: &Registry,
    job: &Job,
    caps: &CapSet,
    request: Spawn,
) -> Result<AgentReply, String> {
    model::validate_message(&request.message)?;
    crate::agent::service::validate_requested_model(request.model.as_deref())?;
    crate::agent::service::validate_requested_reasoning_effort(
        request.reasoning_effort.as_deref(),
    )?;
    let owner_uid = job
        .owner_uid
        .filter(|uid| *uid != 0)
        .ok_or("missing task owner")?;
    let _guard = AGENTS.lock().map_err(|_| "agent registry is unavailable")?;
    let caller = Caller::of(registry, job.session_id.as_deref().unwrap_or_default())?;
    let path = caller.path.join(request.task_name.trim())?;
    if path.depth() > model::MAX_DEPTH {
        return Err(format!(
            "agents can be nested at most {} levels below /root; do this task yourself",
            model::MAX_DEPTH
        ));
    }
    let tree = registry.tree(&caller.root);
    if tree.iter().any(|record| record.path == path.as_str()) {
        return Err(format!(
            "agent {path} already exists; use followup_task or send_message to give it more work, or pick another task_name"
        ));
    }
    let active = active_jobs(store)?;
    let running = std::iter::once(caller.root.as_str())
        .chain(tree.iter().map(|record| record.session_id.as_str()))
        .filter(|sid| active.contains_key(*sid))
        .count();
    if running >= model::MAX_ACTIVE_AGENTS {
        return Err(format!(
            "{running} agents in this conversation are already working (limit {}); wait for one to finish",
            model::MAX_ACTIVE_AGENTS
        ));
    }
    if store
        .cancellation_requested(&job.id)
        .map_err(|error| error.to_string())?
    {
        return Err("the task was cancelled".into());
    }
    crate::workspaces::association::check_job(job)?;
    let owner_home = super::system_caps::verified_owner_home(owner_uid)?;
    let workspace = crate::agent::workspace::resolve(owner_uid, job.workspace.as_deref())?;
    let client = SessionClient::new(SessionSource::DelegatedAgent, false, job.client.local);
    let (session_id, ()) = super::tasks::create_agent_session_with_client(
        title(path.name(), &request.message),
        owner_uid,
        &owner_home,
        client,
        Some(caps),
        |_| Ok(()),
    )?;
    let now = now_ms();
    registry
        .write_record(&Record {
            session_id: session_id.clone(),
            root: caller.root.clone(),
            path: path.to_string(),
            parent: caller.session_id.clone(),
            owner_uid,
            created_at_ms: now,
        })
        .map_err(|error| format!("record agent {path}: {error}"))?;
    let template = Template {
        owner_uid,
        local: job.client.local,
        workspace: Some(workspace.to_string_lossy().into_owned()),
        workspace_id: job.workspace_id.clone(),
        model: request.model.or_else(|| job.requested_model.clone()),
        reasoning_effort: request
            .reasoning_effort
            .or_else(|| job.requested_reasoning_effort.clone()),
        max_turns: job.max_turns,
    };
    registry
        .write_state(
            &session_id,
            &State {
                status: AgentStatus::PendingInit,
                template,
                updated_at_ms: now,
            },
        )
        .map_err(|error| format!("record agent {path}: {error}"))?;
    registry
        .deliver(
            &session_id,
            &mail(
                MailKind::NewTask,
                &path,
                &caller.path,
                request.message,
                true,
            ),
        )
        .map_err(|error| format!("deliver the task to {path}: {error}"))?;
    start_turn(store, registry, &session_id, request.fork_context)?;
    Ok(AgentReply::Spawned {
        task_name: path.to_string(),
    })
}

fn send(
    store: &Store,
    registry: &Registry,
    session_id: &str,
    target: &str,
    message: String,
    trigger: bool,
) -> Result<AgentReply, String> {
    model::validate_message(&message)?;
    let _guard = AGENTS.lock().map_err(|_| "agent registry is unavailable")?;
    let caller = Caller::of(registry, session_id)?;
    let (target_sid, target_path) = caller.resolve(registry, target)?;
    if target_sid == caller.session_id {
        return Err("an agent can't send a message to itself".into());
    }
    if trigger && target_path.is_root() {
        return Err("Follow-up tasks can't target the root agent".into());
    }
    let kind = if trigger {
        MailKind::NewTask
    } else {
        MailKind::Message
    };
    registry
        .deliver(
            &target_sid,
            &mail(kind, &target_path, &caller.path, message, trigger),
        )
        .map_err(|error| format!("deliver the message to {target_path}: {error}"))?;
    if trigger {
        start_turn(store, registry, &target_sid, None)?;
    }
    Ok(AgentReply::Delivered {
        target: target_path.to_string(),
    })
}

fn interrupt(
    store: &Store,
    registry: &Registry,
    job: &Job,
    session_id: &str,
    target: &str,
) -> Result<AgentReply, String> {
    let owner_uid = job
        .owner_uid
        .filter(|uid| *uid != 0)
        .ok_or("missing task owner")?;
    let caller = Caller::of(registry, session_id)?;
    let (target_sid, _) = caller.resolve(registry, target)?;
    if target_sid == caller.session_id {
        return Err("an agent can't interrupt itself; finish your turn instead".into());
    }
    let active = active_jobs(store)?;
    let previous_status = status_of(registry, &active, &target_sid);
    if let Some((_, job_id)) = active.get(&target_sid) {
        super::tasks::interrupt_job(store, job_id, owner_uid)?;
    }
    Ok(AgentReply::Interrupted { previous_status })
}

fn list(
    store: &Store,
    registry: &Registry,
    caller: &Caller,
    prefix: Option<&str>,
) -> Result<AgentReply, String> {
    let prefix = prefix
        .map(|prefix| caller.path.resolve(prefix))
        .transpose()?;
    let active = active_jobs(store)?;
    let agents = std::iter::once((caller.root.clone(), AgentPath::root()))
        .chain(
            registry
                .tree(&caller.root)
                .into_iter()
                .filter_map(|record| {
                    Some((record.session_id, AgentPath::parse(&record.path).ok()?))
                }),
        )
        .filter(|(_, path)| {
            prefix
                .as_ref()
                .is_none_or(|prefix| path.starts_with(prefix))
        })
        .map(|(sid, path)| AgentEntry {
            agent_name: path.to_string(),
            agent_status: status_of(registry, &active, &sid),
        })
        .collect();
    Ok(AgentReply::Listed { agents })
}

/// Record an agent job's lifecycle and route its outcome. Called for
/// every job phase from the daemon's job store; it only writes files so
/// it is safe under any store lock, and turn starts run on a thread.
pub(crate) fn task_event(store: &Store, job: &Job, phase: &str) {
    if !job.can_use_agents() {
        return;
    }
    let Some(session_id) = job.session_id.clone() else {
        return;
    };
    let status = match phase {
        "started" | "resumed" => AgentStatus::Running,
        "waiting" => AgentStatus::WaitingApproval,
        "completed" => AgentStatus::Completed,
        "failed" => AgentStatus::Errored,
        "cancelled" => AgentStatus::Interrupted,
        _ => return,
    };
    let Some(template) = Template::from_job(job) else {
        return;
    };
    let registry = Registry::open(store);
    if let Err(error) = registry.write_state(
        &session_id,
        &State {
            status,
            template,
            updated_at_ms: now_ms(),
        },
    ) {
        tracing::warn!(task = %job.id, %error, "agents: could not record agent status");
    }
    if !matches!(
        status,
        AgentStatus::Completed | AgentStatus::Errored | AgentStatus::Interrupted
    ) {
        return;
    }
    if let Err(error) = registry.release(&session_id, &job.id) {
        tracing::warn!(task = %job.id, %error, "agents: could not release unacknowledged mail");
    }
    let mut wake = Vec::new();
    if status != AgentStatus::Interrupted {
        if let Some(record) = registry.record(&session_id) {
            let payload = match status {
                AgentStatus::Completed => final_answer(job.response.as_deref().unwrap_or_default()),
                _ => format!(
                    "Agent errored: {}\n\n{ERROR_NEXT_ACTION}",
                    clip(job.error.as_deref().unwrap_or("unknown error"), 4 * 1024)
                ),
            };
            let delivered = AgentPath::parse(&record.path).and_then(|path| {
                let parent = path.parent().ok_or("agent record has no parent")?;
                registry
                    .deliver(
                        &record.parent,
                        &mail(MailKind::FinalAnswer, &parent, &path, payload, true),
                    )
                    .map_err(|error| error.to_string())
            });
            match delivered {
                Ok(()) => wake.push(record.parent),
                Err(error) => {
                    tracing::warn!(task = %job.id, %error, "agents: could not report to the parent agent")
                }
            }
        }
        if status == AgentStatus::Completed {
            wake.push(session_id);
        }
    }
    if wake.is_empty() {
        return;
    }
    let store = store.clone();
    std::thread::spawn(move || {
        for session_id in wake {
            if let Err(error) = wake_idle(&store, &session_id) {
                tracing::warn!(session = %session_id, %error, "agents: could not wake agent");
            }
        }
    });
}

/// Tell the owner that an external coding agent waits for their answer.
fn notify_permission(report: &AgentExternalReport, owner_uid: u32) -> Result<Value, String> {
    let session = report.session.as_str();
    let mut draft = NotificationDraft::new(
        "agent",
        "agent.external.permission",
        Severity::Warning,
        tr("Agent task needs approval", "Agent 任务需要批准"),
        bounded_body(report.text.as_str()),
    )
    .dedupe(format!("external:{session}:permission"));
    draft.session_id = Some(session.to_string());
    super::notifications::publish_for_owner(owner_uid, draft)?;
    Ok(json!({}))
}

/// Mail a conversation what an external coding agent did with the prompt it
/// delegated, and wake the conversation unless the agent was stopped. A
/// permission request goes to the owner instead: only they can answer it.
pub(super) fn external_report(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let report: AgentExternalReport = serde_json::from_value(params)
        .map_err(|error| format!("invalid external agent report: {error}"))?;
    if report.kind == ExternalReportKind::Permission {
        return notify_permission(&report, client.require_uid()?);
    }
    let store = Store::open_default().map_err(|error| error.to_string())?;
    let registry = Registry::open(&store);
    let parent = report
        .parent
        .as_ref()
        .ok_or("unknown parent conversation")?
        .as_str();
    if registry
        .state(parent)
        .is_none_or(|state| Some(state.template.owner_uid) != client.uid)
    {
        return Err("unknown parent conversation".into());
    }
    let agent = report.agent.as_str();
    let trigger = report.kind != ExternalReportKind::Stopped;
    registry
        .deliver(
            parent,
            &AgentMail {
                id: uuid::Uuid::new_v4().simple().to_string(),
                kind: MailKind::FinalAnswer,
                recipient: Caller::of(&registry, parent)?.path.to_string(),
                sender: format!("{agent} session {}", report.session.as_str()),
                payload: report.text.as_str().to_string(),
                trigger,
                created_at_ms: now_ms(),
                external: Some(agent.to_string()),
            },
        )
        .map_err(|error| format!("deliver external agent report: {error}"))?;
    if trigger {
        let parent = parent.to_string();
        std::thread::spawn(move || {
            if let Err(error) = wake_idle(&store, &parent) {
                tracing::warn!(session = %parent, %error, "agents: could not wake agent");
            }
        });
    }
    Ok(json!({}))
}

/// Start turns for idle agents with trigger mail, e.g. after a restart.
pub(crate) fn wake_pending(store: &Store) {
    let registry = Registry::open(store);
    let Ok(entries) = fs::read_dir(registry.dir.join("mail")) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(session_id) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if let Err(error) = wake_idle(store, &session_id) {
            tracing::warn!(session = %session_id, %error, "agents: could not wake agent");
        }
    }
}

/// The conversation `session_id` works for: the root of its agent tree, or
/// the session itself.
pub(crate) fn root_session(session_id: &str) -> String {
    Store::open_default()
        .ok()
        .and_then(|store| Registry::open(&store).record(session_id))
        .map_or_else(|| session_id.to_string(), |record| record.root)
}

/// Parent conversation ids for the owner-scoped conversation projection.
pub(crate) fn conversation_paths(
    owner_uid: u32,
    session_ids: &[String],
) -> Result<HashMap<String, (String, String)>, String> {
    let store = Store::open_default().map_err(|error| error.to_string())?;
    let registry = Registry::open(&store);
    let mut parents = HashMap::new();
    for session_id in session_ids {
        if let Some(record) = registry
            .record(session_id)
            .filter(|record| record.owner_uid == owner_uid)
        {
            parents.insert(record.session_id, (record.parent, record.path));
        }
    }
    Ok(parents)
}

/// Start a turn for an idle agent with pending trigger mail. An agent
/// whose last turn was stopped stays stopped until new work targets it.
fn wake_idle(store: &Store, session_id: &str) -> Result<(), String> {
    let registry = Registry::open(store);
    if !registry
        .pending(session_id)
        .map_err(|error| format!("read pending agent mail: {error}"))?
        .iter()
        .any(|(_, mail)| mail.trigger)
    {
        return Ok(());
    }
    let _guard = AGENTS.lock().map_err(|_| "agent registry is unavailable")?;
    if registry
        .state(session_id)
        .is_some_and(|state| state.status == AgentStatus::Interrupted)
    {
        return Ok(());
    }
    start_turn(store, &registry, session_id, None)
}

/// Queue a turn that drains the agent's mail, unless it is already busy
/// (a running turn picks the mail up at its next model request).
fn start_turn(
    store: &Store,
    registry: &Registry,
    session_id: &str,
    fork_context: Option<String>,
) -> Result<(), String> {
    let _admission = store
        .lock_context_admission()
        .map_err(|error| error.to_string())?;
    if !registry
        .pending(session_id)
        .map_err(|error| format!("read pending agent mail: {error}"))?
        .iter()
        .any(|(_, mail)| mail.trigger)
    {
        return Ok(());
    }
    if active_jobs(store)?.contains_key(session_id) {
        return Ok(());
    }
    let state = registry
        .state(session_id)
        .ok_or_else(|| format!("agent {session_id} has no recorded turn settings"))?;
    let template = state.template;
    let record = registry.record(session_id);
    let owner_home = super::system_caps::verified_owner_home(template.owner_uid)?;
    let source = if record.is_some() {
        SessionSource::DelegatedAgent
    } else {
        SessionSource::BrokerTask
    };
    let client = SessionClient::new(source, false, template.local);
    if record.is_some() {
        super::tasks::task_session_meta(session_id, template.owner_uid)?;
    } else {
        super::tasks::prepare_task_session_with_client(
            session_id,
            template.owner_uid,
            &owner_home,
            client,
        )?;
    }
    let mut job = Job::new_pending_with_client(
        model::AGENT_TURN_PROMPT.to_string(),
        None,
        fork_context,
        Some(session_id.to_string()),
        template.max_turns,
        Some(template.owner_uid),
        Some(owner_home.to_string_lossy().into_owned()),
        client,
    );
    job.delegated_from_session_id = record.map(|record| record.parent);
    job.workspace = template.workspace;
    job.workspace_id = template.workspace_id;
    job.requested_model = template.model;
    job.requested_reasoning_effort = template.reasoning_effort;
    store
        .publish_in_context(job)
        .map(|_| ())
        .map_err(|error| format!("start agent turn: {error}"))
}

fn status_of(
    registry: &Registry,
    active: &HashMap<String, (JobStatus, String)>,
    session_id: &str,
) -> AgentStatus {
    match active.get(session_id).map(|(status, _)| *status) {
        Some(JobStatus::Pending) => AgentStatus::PendingInit,
        Some(JobStatus::WaitingApproval) => AgentStatus::WaitingApproval,
        Some(_) => AgentStatus::Running,
        None => match registry.state(session_id).map(|state| state.status) {
            Some(
                status @ (AgentStatus::Completed | AgentStatus::Errored | AgentStatus::Interrupted),
            ) => status,
            Some(_) => AgentStatus::Interrupted,
            None if registry.record(session_id).is_none() => AgentStatus::Completed,
            None => AgentStatus::PendingInit,
        },
    }
}

fn active_jobs(store: &Store) -> Result<HashMap<String, (JobStatus, String)>, String> {
    let mut active = HashMap::new();
    for status in [
        JobStatus::Pending,
        JobStatus::Running,
        JobStatus::WaitingApproval,
    ] {
        for job in store
            .list_bucket(status, None)
            .map_err(|error| error.to_string())?
        {
            if let Some(session_id) = job.session_id {
                active.insert(session_id, (status, job.id));
            }
        }
    }
    Ok(active)
}

fn mail(
    kind: MailKind,
    recipient: &AgentPath,
    sender: &AgentPath,
    payload: String,
    trigger: bool,
) -> AgentMail {
    AgentMail {
        id: uuid::Uuid::new_v4().simple().to_string(),
        kind,
        recipient: recipient.to_string(),
        sender: sender.to_string(),
        payload,
        trigger,
        created_at_ms: now_ms(),
        external: None,
    }
}

fn final_answer(response: &str) -> String {
    if response.len() <= model::MAX_MESSAGE_BYTES {
        return response.to_string();
    }
    let suffix = "\n\n[Answer truncated; the full answer is in this agent's conversation.]";
    format!(
        "{}{suffix}",
        clip(response, model::MAX_MESSAGE_BYTES - suffix.len())
    )
}

fn clip(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn title(name: &str, message: &str) -> String {
    let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut title = format!("{name} · {message}");
    if title.chars().count() > 80 {
        title = format!("{}…", title.chars().take(79).collect::<String>());
    }
    title
}

fn safe(id: &str) -> Option<&str> {
    (!id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'))
    .then_some(id)
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid agent session id")
}

fn ensure_dir(path: &std::path::Path) -> io::Result<()> {
    crate::agent::util::ensure_durable_private_dir(path)
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &std::path::Path) -> Option<T> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn write_json<T: Serialize>(path: &std::path::Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    crate::agent::util::atomic_write_with_fsync(path, &bytes)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}
