//! External coding agents driven over the Agent Client Protocol (ACP).
//!
//! Each open session owns one agent process speaking newline-delimited
//! JSON-RPC on stdio. The process lives while the session has viewers or
//! queued work and is reaped after it idles. Reopening a stored session
//! starts a fresh process and asks the agent to `session/load`, which replays
//! its history as ordinary `session/update` notifications.
//!
//! The bridge keeps only each session's identity and placement on disk; the
//! agent owns the transcript.
//!
//! A prompt the system Agent delegated is reported to its conversation through
//! `yuosd` when the turn ends. A permission request that nobody answers at once
//! is reported too, and `yuosd` notifies the user.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Notify, broadcast, mpsc, oneshot, watch};
use yuos_agent_protocol::{
    ExternalAgentInfo, ExternalChoice, ExternalEvent, ExternalPermissionDecision,
    ExternalPermissionDetails, ExternalPermissionOption, ExternalPermissionRequest,
    ExternalPlanEntry, ExternalPrompt, ExternalPromptRequest, ExternalReview, ExternalSession,
};

mod operation;

use operation::{Operation, abridge, describe, event_id, merge, supersede};

const IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// A user who watches the session answers its permission card before this.
const PERMISSION_NOTICE_DELAY: Duration = Duration::from_secs(10);
const MAX_LINE_BYTES: usize = 32 * 1024 * 1024;

// ---------------------------------------------------------------- registry

#[derive(Debug, Clone, Deserialize)]
pub struct AgentSpec {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub install_hint: Option<String>,
}

fn builtin(id: &str, name: &str, command: &str, args: &[&str], hint: &str) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        name: name.into(),
        command: command.into(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        install_hint: Some(hint.into()),
    }
}

/// Built-in ACP launch commands (after Orca's launch registry) followed by
/// the user's `~/.config/yuos/external-agents.json`, whose entries replace
/// built-ins with the same id.
pub fn agents() -> Vec<AgentSpec> {
    let mut agents = vec![
        builtin("copilot", "Copilot", "copilot", &["--acp"], "npm install -g @github/copilot"),
        builtin(
            "claude",
            "Claude Code",
            "claude-agent-acp",
            &[],
            "npm install -g @agentclientprotocol/claude-agent-acp",
        ),
        builtin("codex", "Codex", "codex-acp", &[], "npm install -g @agentclientprotocol/codex-acp"),
        builtin(
            "gemini",
            "Gemini",
            "gemini",
            &["--acp", "--approval-mode", "default"],
            "npm install -g @google/gemini-cli",
        ),
        builtin("opencode", "OpenCode", "opencode", &["acp"], "npm install -g opencode-ai"),
        builtin("qwen", "Qwen Code", "qwen", &["--acp"], "npm install -g @qwen-code/qwen-code"),
        builtin("cursor", "Cursor", "cursor-agent", &["--disable-auto-update", "acp"], "curl https://cursor.com/install -fsS | bash"),
        builtin("goose", "Goose", "goose", &["acp"], "https://block.github.io/goose"),
        builtin("kimi", "Kimi", "kimi", &["acp"], "uv tool install kimi-cli"),
        builtin("auggie", "Auggie", "auggie", &["--acp"], "npm install -g @augmentcode/auggie"),
        builtin("droid", "Droid", "droid", &["exec", "--output-format", "acp"], "curl -fsSL https://app.factory.ai/cli | sh"),
        builtin("cline", "Cline", "cline", &["--acp"], "npm install -g cline"),
    ];
    if let Some(path) = config_dir().map(|dir| dir.join("yuos/external-agents.json"))
        && let Ok(bytes) = std::fs::read(&path)
    {
        match serde_json::from_slice::<Vec<AgentSpec>>(&bytes) {
            Ok(custom) => {
                for spec in custom {
                    agents.retain(|agent| agent.id != spec.id);
                    agents.push(spec);
                }
            }
            Err(error) => tracing::warn!(path = %path.display(), %error, "invalid external agent config"),
        }
    }
    agents
}

pub fn find_agent(id: &str) -> Option<AgentSpec> {
    agents().into_iter().find(|agent| agent.id == id)
}

fn agent_name(id: &str) -> String {
    find_agent(id).map_or_else(|| id.to_string(), |agent| agent.name)
}

pub fn agent_infos() -> Vec<ExternalAgentInfo> {
    agents()
        .into_iter()
        .map(|agent| ExternalAgentInfo {
            available: resolve_command(&agent.command).is_some(),
            id: agent.id,
            name: agent.name,
            install_hint: agent.install_hint,
        })
        .collect()
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".config")))
}

fn search_path() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = home_dir() {
        dirs.extend([
            home.join(".local/bin"),
            home.join(".npm-global/bin"),
            home.join(".bun/bin"),
            home.join(".cargo/bin"),
        ]);
    }
    dirs.extend(["/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    dirs
}

fn resolve_command(command: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let executable = |path: &Path| {
        std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    if command.contains('/') {
        let path = PathBuf::from(command);
        return executable(&path).then_some(path);
    }
    search_path()
        .into_iter()
        .map(|dir| dir.join(command))
        .find(|path| executable(path))
}

// ------------------------------------------------------------------- store

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    id: String,
    agent: String,
    #[serde(default)]
    provider_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    has_prompted: Option<bool>,
    cwd: String,
    title: String,
    #[serde(default)]
    parent_id: Option<String>,
    created_ms: i64,
    updated_ms: i64,
    #[serde(default)]
    archived: bool,
    /// A delegated prompt has not been reported yet.
    #[serde(default)]
    report: bool,
}

fn state_path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("yuos/external-agents/sessions.json")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn random_id() -> String {
    use std::io::Read;
    let mut bytes = [0u8; 12];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut file| file.read_exact(&mut bytes));
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

// ----------------------------------------------------------------- manager

pub struct Manager {
    path: PathBuf,
    records: Mutex<Vec<Record>>,
    live: Mutex<HashMap<String, Arc<Live>>>,
    /// Counts changes to what [`Manager::list`] returns.
    changes: Arc<watch::Sender<u64>>,
}

pub type SharedManager = Arc<Manager>;

impl Manager {
    pub fn load() -> SharedManager {
        let path = state_path();
        let records = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Arc::new(Self {
            path,
            records: Mutex::new(records),
            live: Mutex::new(HashMap::new()),
            changes: Arc::new(watch::Sender::new(0)),
        })
    }

    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    fn save(&self, records: &[Record]) {
        let result = (|| -> std::io::Result<()> {
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let temp = self.path.with_extension("json.tmp");
            std::fs::write(&temp, serde_json::to_vec_pretty(records)?)?;
            std::fs::rename(&temp, &self.path)
        })();
        if let Err(error) = result {
            tracing::warn!(path = %self.path.display(), %error, "saving external agent sessions failed");
        }
        self.changes.send_modify(|count| *count += 1);
    }

    fn update_record(&self, id: &str, change: impl FnOnce(&mut Record)) -> Option<Record> {
        let mut records = self.records.lock().unwrap();
        let record = records.iter_mut().find(|record| record.id == id)?;
        change(record);
        record.updated_ms = now_ms();
        let record = record.clone();
        self.save(&records);
        Some(record)
    }

    fn record(&self, id: &str) -> Option<Record> {
        self.records.lock().unwrap().iter().find(|record| record.id == id).cloned()
    }

    fn view(&self, record: &Record) -> ExternalSession {
        let (running, waiting) = self
            .live
            .lock()
            .unwrap()
            .get(&record.id)
            .map_or((false, false), |live| (live.is_busy(), live.is_waiting()));
        ExternalSession {
            id: record.id.clone(),
            agent_name: agent_name(&record.agent),
            agent: record.agent.clone(),
            title: record.title.clone(),
            cwd: record.cwd.clone(),
            parent_id: record.parent_id.clone(),
            created_ms: record.created_ms,
            updated_ms: record.updated_ms,
            archived: record.archived,
            running,
            waiting,
        }
    }

    pub fn list(&self) -> Vec<ExternalSession> {
        let records = self.records.lock().unwrap().clone();
        records.iter().map(|record| self.view(record)).collect()
    }

    pub fn get(&self, id: &str) -> Option<ExternalSession> {
        self.record(id).map(|record| self.view(&record))
    }

    pub fn create(
        &self,
        agent: &str,
        cwd: Option<String>,
        parent_id: Option<String>,
        title: Option<String>,
    ) -> Result<ExternalSession, String> {
        let spec = find_agent(agent).ok_or_else(|| format!("Unknown agent `{agent}`"))?;
        if resolve_command(&spec.command).is_none() {
            return Err(format!("{} is not installed", spec.name));
        }
        let cwd = match cwd {
            Some(cwd) => PathBuf::from(cwd),
            None => home_dir().ok_or("HOME is not set")?,
        };
        let cwd = cwd.canonicalize().map_err(|error| format!("Invalid working directory: {error}"))?;
        if !cwd.is_dir() {
            return Err("Working directory is not a directory".into());
        }
        let now = now_ms();
        let record = Record {
            id: random_id(),
            agent: spec.id,
            provider_session_id: None,
            has_prompted: Some(false),
            cwd: cwd.to_string_lossy().into_owned(),
            title: title.filter(|title| !title.trim().is_empty()).unwrap_or(spec.name),
            parent_id,
            created_ms: now,
            updated_ms: now,
            archived: false,
            report: false,
        };
        let mut records = self.records.lock().unwrap();
        records.push(record.clone());
        self.save(&records);
        drop(records);
        Ok(self.view(&record))
    }

    pub fn update(&self, id: &str, title: Option<String>, archived: Option<bool>) -> Option<ExternalSession> {
        let record = self.update_record(id, |record| {
            if let Some(title) = title.filter(|title| !title.trim().is_empty()) {
                record.title = title;
            }
            if let Some(archived) = archived {
                record.archived = archived;
            }
        })?;
        if record.archived {
            self.stop(id);
        }
        Some(self.view(&record))
    }

    pub fn delete(self: &Arc<Self>, id: &str) -> bool {
        self.stop(id);
        let mut records = self.records.lock().unwrap();
        let before = records.len();
        records.retain(|record| record.id != id);
        let removed = records.len() != before;
        if removed {
            self.save(&records);
        }
        removed
    }

    fn stop(&self, id: &str) {
        if let Some(live) = self.live.lock().unwrap().remove(id) {
            live.shutdown();
        }
    }

    /// The session if its agent process already runs.
    pub fn running(&self, id: &str) -> Option<Arc<Live>> {
        self.live.lock().unwrap().get(id).cloned()
    }

    /// The running session, starting its agent process when needed.
    pub fn live(self: &Arc<Self>, id: &str) -> Option<Arc<Live>> {
        let record = self.record(id)?;
        let mut map = self.live.lock().unwrap();
        if let Some(live) = map.get(id) {
            return Some(live.clone());
        }
        let live = Arc::new(Live::new(record, self.changes.clone()));
        map.insert(id.to_string(), live.clone());
        drop(map);
        let manager = self.clone();
        let task_live = live.clone();
        tokio::spawn(async move {
            let result = drive(&manager, &task_live).await;
            if let Err(message) = &result {
                task_live.emit(ExternalEvent::Error { message: message.clone() });
            }
            task_live.shutdown();
            if task_live.has_delegated_prompt() {
                let reason = result.err().unwrap_or_else(|| "the session was closed".into());
                task_live.report("finished", &format!("The task did not start: {reason}"));
            }
            manager.set_report(&task_live.record.id, false);
            let mut map = manager.live.lock().unwrap();
            if map.get(&task_live.record.id).is_some_and(|current| Arc::ptr_eq(current, &task_live)) {
                map.remove(&task_live.record.id);
            }
        });
        Some(live)
    }

    pub fn prompt(self: &Arc<Self>, id: &str, request: ExternalPromptRequest) -> Option<String> {
        if request.report {
            self.set_report(id, true);
        }
        Some(self.live(id)?.enqueue(request))
    }

    fn set_report(&self, id: &str, report: bool) {
        if self.record(id).is_some_and(|record| record.report != report) {
            self.update_record(id, |record| record.report = report);
        }
    }

    /// Report the delegated prompts that a previous bridge process left open.
    pub fn report_interrupted(&self) {
        let records = self.records.lock().unwrap().clone();
        for record in records.iter().filter(|record| record.report) {
            self.set_report(&record.id, false);
            report(record, "finished", "The Agent bridge restarted before the task finished.");
        }
    }
}

// ----------------------------------------------------------------- reports

const MAX_REPLY_BYTES: usize = 32 * 1024;

/// The end of `text` that fits in one report or status reply.
fn tail(text: &str) -> &str {
    let mut start = text.len().saturating_sub(MAX_REPLY_BYTES);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// Tell `yuosd` what happened in a session.
fn report(record: &Record, kind: &str, text: &str) {
    let text: String = tail(text)
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\t' | '\n' | '\r'))
        .collect();
    let params = json!({
        "session": record.id,
        "agent": record.agent,
        "parent": record.parent_id,
        "kind": kind,
        "text": text,
    });
    tokio::spawn(async move {
        let sent = async {
            yuosd_client::Client::from_env()?
                .call(yuosd_client::Command::AgentExternalReport, params)
                .await
        };
        if let Err(error) = sent.await {
            tracing::warn!(%error, "external agent report was not delivered");
        }
    });
}

// --------------------------------------------------------------- live state

struct Queued {
    id: String,
    request: ExternalPromptRequest,
}

#[derive(Default)]
struct LiveState {
    log: Vec<ExternalEvent>,
    queue: VecDeque<Queued>,
    running: bool,
    ready: bool,
    conn: Option<Arc<Conn>>,
    provider_session_id: Option<String>,
    /// The current turn was cancelled, so its late requests are too.
    cancelling: bool,
    /// What the agent last said about each tool call, by its ID.
    tool_calls: HashMap<String, Value>,
    /// Unanswered permission requests, oldest first.
    permissions: Vec<PendingPermission>,
    models: Vec<ExternalChoice>,
    current_model: Option<String>,
    modes: Vec<ExternalChoice>,
    current_mode: Option<String>,
    closed: bool,
    reply: String,
    stop_reason: Option<String>,
    error: Option<String>,
    user_message_id: Option<String>,
}

impl LiveState {
    /// The recorded tool call overlaid with what `explicit` says about it.
    fn tool_call(&self, explicit: &Value) -> Value {
        let known = tool_call_id(explicit).and_then(|id| self.tool_calls.get(id));
        let mut call = known.cloned().unwrap_or_else(|| json!({"toolCallId": explicit["toolCallId"]}));
        merge(&mut call, explicit);
        call
    }

    /// Describe the pending requests for tool call `id` again and return the
    /// events of those that changed.
    fn refresh(&mut self, id: &str) -> Vec<ExternalEvent> {
        let mut events = Vec::new();
        for index in 0..self.permissions.len() {
            if self.permissions[index].explicit["toolCallId"] != id {
                continue;
            }
            let operation = describe(&self.tool_call(&self.permissions[index].explicit));
            let permission = &mut self.permissions[index];
            if operation != permission.operation {
                permission.operation = operation;
                events.push(permission.event());
            }
        }
        events
    }
}

/// A session's progress as seen by a delegating agent.
#[derive(Debug, Serialize)]
pub struct Status {
    pub running: bool,
    pub ready: bool,
    pub reply: String,
    pub stop_reason: Option<String>,
    pub error: Option<String>,
    /// The latest `permission_request` event of each unanswered request.
    pub pending_permissions: Vec<ExternalEvent>,
}

struct PendingPermission {
    request_id: String,
    rpc_id: Value,
    /// The tool call fields that the request itself gave and no later update
    /// replaced. The session's record of the call supplies the others.
    explicit: Value,
    options: Vec<ExternalPermissionOption>,
    operation: Operation,
}

impl PendingPermission {
    fn event(&self) -> ExternalEvent {
        let operation = &self.operation;
        ExternalEvent::PermissionRequest(ExternalPermissionRequest {
            request_id: self.request_id.clone(),
            title: operation.title.clone(),
            options: self.options.clone(),
            review: operation.review,
            review_reason: operation.reasons.clone(),
            operation_json: operation.json.clone().filter(|_| operation.review == ExternalReview::Phone),
            operation_sha256: operation.sha256.clone(),
        })
    }
}

/// Why a permission request was not answered. It stays pending if it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionError {
    NotPending,
    UnknownOption,
    Changed,
    TooLong,
}

pub struct Live {
    record: Record,
    state: Mutex<LiveState>,
    events: broadcast::Sender<ExternalEvent>,
    wake: Notify,
    changes: Arc<watch::Sender<u64>>,
}

impl Live {
    fn new(record: Record, changes: Arc<watch::Sender<u64>>) -> Self {
        Self {
            record,
            state: Mutex::new(LiveState::default()),
            events: broadcast::channel(4096).0,
            wake: Notify::new(),
            changes,
        }
    }

    fn is_busy(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.running || !state.queue.is_empty()
    }

    fn is_waiting(&self) -> bool {
        !self.state.lock().unwrap().permissions.is_empty()
    }

    fn has_delegated_prompt(&self) -> bool {
        self.state.lock().unwrap().queue.iter().any(|prompt| prompt.request.report)
    }

    fn report(&self, kind: &str, text: &str) {
        report(&self.record, kind, text);
    }

    /// The retained log plus a receiver for everything after it.
    pub fn subscribe(&self) -> (Vec<ExternalEvent>, broadcast::Receiver<ExternalEvent>) {
        let state = self.state.lock().unwrap();
        (state.log.clone(), self.events.subscribe())
    }

    fn emit(&self, event: ExternalEvent) {
        self.publish(&mut self.state.lock().unwrap(), event);
    }

    /// Log and send `event` while the caller still holds the state it describes,
    /// so viewers see events in the order the state changed.
    fn publish(&self, state: &mut LiveState, event: ExternalEvent) {
        match &event {
            ExternalEvent::UserMessage { .. } | ExternalEvent::UserChunk { .. } | ExternalEvent::Reset => {
                state.reply.clear();
                state.stop_reason = None;
                state.error = None;
            }
            ExternalEvent::MessageChunk { text } => state.reply.push_str(text),
            ExternalEvent::TurnEnded { stop_reason } => state.stop_reason = Some(stop_reason.clone()),
            ExternalEvent::Error { message } => state.error = Some(message.clone()),
            _ => {}
        }
        Self::retain(&mut state.log, event.clone());
        if matches!(
            event,
            ExternalEvent::Status { .. }
                | ExternalEvent::Queue { .. }
                | ExternalEvent::PermissionRequest(_)
                | ExternalEvent::PermissionResolved { .. }
        ) {
            self.changes.send_modify(|count| *count += 1);
        }
        let _ = self.events.send(event);
    }

    /// Append to the log, merging consecutive text chunks so replay stays small.
    fn retain(log: &mut Vec<ExternalEvent>, event: ExternalEvent) {
        match (log.last_mut(), &event) {
            (Some(ExternalEvent::MessageChunk { text }), ExternalEvent::MessageChunk { text: more })
            | (Some(ExternalEvent::ThoughtChunk { text }), ExternalEvent::ThoughtChunk { text: more }) => {
                text.push_str(more);
            }
            (Some(ExternalEvent::UserMessage { text, .. }), ExternalEvent::UserChunk { text: more }) => {
                text.push_str(more);
            }
            (_, ExternalEvent::UserChunk { text }) => log.push(ExternalEvent::UserMessage { text: text.clone(), images: 0 }),
            (_, ExternalEvent::Reset) => log.clear(),
            // The log holds just the pending cards, in the order of the status.
            (_, ExternalEvent::PermissionRequest(request)) => {
                match log.iter_mut().find(|entry| is_card(entry, &request.request_id)) {
                    Some(card) => *card = event,
                    None => log.push(event),
                }
            }
            (_, ExternalEvent::PermissionResolved { request_id }) => log.retain(|entry| !is_card(entry, request_id)),
            _ => log.push(event),
        }
    }

    fn emit_status(&self) {
        let (running, ready) = {
            let state = self.state.lock().unwrap();
            (state.running, state.ready)
        };
        self.emit(ExternalEvent::Status { running, ready });
    }

    fn emit_queue(&self) {
        let prompts = self
            .state
            .lock()
            .unwrap()
            .queue
            .iter()
            .map(|prompt| ExternalPrompt { id: prompt.id.clone(), text: prompt.request.text.clone() })
            .collect();
        self.emit(ExternalEvent::Queue { prompts });
    }

    pub fn status(&self) -> Status {
        let state = self.state.lock().unwrap();
        Status {
            running: state.running || !state.queue.is_empty() || (!state.ready && !state.closed),
            ready: state.ready,
            reply: tail(&state.reply).to_string(),
            stop_reason: state.stop_reason.clone(),
            error: state.error.clone(),
            pending_permissions: state.permissions.iter().map(PendingPermission::event).collect(),
        }
    }

    fn enqueue(&self, request: ExternalPromptRequest) -> String {
        let id = random_id();
        self.state.lock().unwrap().queue.push_back(Queued { id: id.clone(), request });
        self.emit_queue();
        self.wake.notify_one();
        id
    }

    pub fn remove_queued(&self, prompt_id: &str) {
        let removed = {
            let mut state = self.state.lock().unwrap();
            let index = state.queue.iter().position(|prompt| prompt.id == prompt_id);
            index.and_then(|index| state.queue.remove(index))
        };
        self.emit_queue();
        self.report_dropped(removed);
    }

    fn report_dropped(&self, prompts: impl IntoIterator<Item = Queued>) {
        if prompts.into_iter().any(|prompt| prompt.request.report) {
            self.report("stopped", "The task was removed from the queue before it started.");
        }
    }

    pub fn cancel(&self) {
        let dropped = {
            let mut state = self.state.lock().unwrap();
            state.cancelling = state.running;
            self.cancel_permissions(&mut state);
            if let (Some(conn), Some(session)) = (&state.conn, &state.provider_session_id) {
                conn.notify("session/cancel", json!({"sessionId": session}));
            }
            std::mem::take(&mut state.queue)
        };
        self.emit_queue();
        self.report_dropped(dropped);
    }

    /// Take the request at `index`, answer the agent and remove the card.
    fn settle(&self, state: &mut LiveState, index: usize, outcome: Value) {
        let PendingPermission { request_id, rpc_id, .. } = state.permissions.remove(index);
        if let Some(conn) = &state.conn {
            conn.respond(rpc_id, json!({"outcome": outcome}));
        }
        self.publish(state, ExternalEvent::PermissionResolved { request_id });
    }

    fn cancel_permissions(&self, state: &mut LiveState) {
        while !state.permissions.is_empty() {
            self.settle(state, 0, json!({"outcome": "cancelled"}));
        }
    }

    pub fn permission_details(&self, request_id: &str) -> Result<ExternalPermissionDetails, PermissionError> {
        let state = self.state.lock().unwrap();
        let permission = state
            .permissions
            .iter()
            .find(|permission| permission.request_id == request_id)
            .ok_or(PermissionError::NotPending)?;
        let operation = permission.operation.clone();
        Ok(ExternalPermissionDetails {
            request_id: request_id.to_string(),
            review: operation.review,
            review_reason: operation.reasons,
            operation_json: operation.json,
            operation_sha256: operation.sha256,
        })
    }

    /// Answer a request. Anything but a refusal must name the digest of the
    /// operation as it is now, checked under the lock that takes the request.
    pub fn decide_permission(&self, decision: ExternalPermissionDecision) -> Result<(), PermissionError> {
        let mut state = self.state.lock().unwrap();
        let index = state
            .permissions
            .iter()
            .position(|permission| permission.request_id == decision.request_id)
            .ok_or(PermissionError::NotPending)?;
        let outcome = match decision.option_id {
            None => json!({"outcome": "cancelled"}),
            Some(option_id) => {
                let PendingPermission { options, operation, .. } = &state.permissions[index];
                let mut chosen = options.iter().filter(|option| option.id == option_id).peekable();
                if chosen.peek().is_none() {
                    return Err(PermissionError::UnknownOption);
                }
                if !chosen.all(|option| option.kind.starts_with("reject")) {
                    if operation.review == ExternalReview::None {
                        return Err(PermissionError::TooLong);
                    }
                    if decision.operation_sha256.as_ref() != Some(&operation.sha256) {
                        return Err(PermissionError::Changed);
                    }
                }
                json!({"outcome": "selected", "optionId": option_id})
            }
        };
        self.settle(&mut state, index, outcome);
        Ok(())
    }

    pub async fn set_model(&self, model: String) -> Result<(), String> {
        let (conn, session) = self.connection()?;
        conn.request("session/set_model", json!({"sessionId": session, "modelId": model})).await?;
        let (available, current) = {
            let mut state = self.state.lock().unwrap();
            state.current_model = Some(model);
            (state.models.clone(), state.current_model.clone())
        };
        self.emit(ExternalEvent::Models { available, current });
        Ok(())
    }

    pub async fn set_mode(&self, mode: String) -> Result<(), String> {
        let (conn, session) = self.connection()?;
        conn.request("session/set_mode", json!({"sessionId": session, "modeId": mode})).await?;
        self.apply_mode(mode);
        Ok(())
    }

    fn apply_mode(&self, mode: String) {
        let (available, current) = {
            let mut state = self.state.lock().unwrap();
            state.current_mode = Some(mode);
            (state.modes.clone(), state.current_mode.clone())
        };
        self.emit(ExternalEvent::Modes { available, current });
    }

    fn connection(&self) -> Result<(Arc<Conn>, String), String> {
        let state = self.state.lock().unwrap();
        match (&state.conn, &state.provider_session_id, state.ready) {
            (Some(conn), Some(session), true) => Ok((conn.clone(), session.clone())),
            _ => Err("The agent is still starting".into()),
        }
    }

    fn shutdown(&self) {
        let conn = {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                return;
            }
            state.closed = true;
            state.running = false;
            state.ready = false;
            self.cancel_permissions(&mut state);
            state.conn.take()
        };
        if let Some(conn) = conn {
            conn.kill();
        }
        self.emit_status();
        self.wake.notify_one();
    }

    fn handle_request(self: &Arc<Self>, conn: &Arc<Conn>, id: Value, method: &str, params: &Value) {
        if method != "session/request_permission" {
            conn.respond_error(id, -32601, "Method not supported by the Yu Agent bridge");
            return;
        }
        let request_id = random_id();
        let call = &params["toolCall"];
        let options = params["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|option| {
                Some(ExternalPermissionOption {
                    id: option["optionId"].as_str()?.to_string(),
                    name: option["name"].as_str().unwrap_or_default().to_string(),
                    kind: option["kind"].as_str().unwrap_or_default().to_string(),
                })
            })
            .collect();
        {
            let mut state = self.state.lock().unwrap();
            if !state.running || state.cancelling {
                conn.respond(id, json!({"outcome": {"outcome": "cancelled"}}));
                return;
            }
            let tool_id = tool_call_id(call);
            let mut explicit = json!({"toolCallId": tool_id});
            merge(&mut explicit, call);
            let merged = state.tool_call(&explicit);
            let operation = describe(&merged);
            if let Some(tool_id) = tool_id {
                let mut event = tool_call_event(tool_id, &merged);
                if operation.too_long() {
                    abridge(&mut event, false);
                }
                self.publish(&mut state, event);
                state.tool_calls.insert(tool_id.to_string(), merged);
                for event in state.refresh(tool_id) {
                    self.publish(&mut state, event);
                }
            }
            let permission =
                PendingPermission { request_id: request_id.clone(), rpc_id: id, explicit, options, operation };
            let event = permission.event();
            state.permissions.push(permission);
            self.publish(&mut state, event);
        }
        let live = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(PERMISSION_NOTICE_DELAY).await;
            let title = {
                let state = live.state.lock().unwrap();
                let pending = state.permissions.iter().find(|permission| permission.request_id == request_id);
                pending.map(|permission| permission.operation.title.clone())
            };
            if let Some(title) = title {
                live.report("permission", &format!("{}: {title}", agent_name(&live.record.agent)));
            }
        });
    }

    fn handle_update(self: &Arc<Self>, manager: &Manager, update: &Value) {
        let text = || content_text(&update["content"]);
        let event = match update["sessionUpdate"].as_str().unwrap_or_default() {
            "user_message_chunk" => {
                let id = update["messageId"].as_str().map(ToOwned::to_owned);
                let mut state = self.state.lock().unwrap();
                if id.is_some() && id != state.user_message_id {
                    state.user_message_id = id;
                    ExternalEvent::UserMessage { text: text(), images: 0 }
                } else {
                    ExternalEvent::UserChunk { text: text() }
                }
            }
            "agent_message_chunk" => ExternalEvent::MessageChunk { text: text() },
            "agent_thought_chunk" => ExternalEvent::ThoughtChunk { text: text() },
            "tool_call" => {
                let event = tool_call_event(update["toolCallId"].as_str().unwrap_or_default(), update);
                self.update_tool_call(update, true, event);
                return;
            }
            "tool_call_update" => {
                let event = ExternalEvent::ToolCallUpdate {
                    id: event_id(update["toolCallId"].as_str().unwrap_or_default()),
                    title: update["title"].as_str().map(ToOwned::to_owned),
                    status: update["status"].as_str().map(ToOwned::to_owned),
                    output: tool_output(update),
                };
                self.update_tool_call(update, false, event);
                return;
            }
            "plan" => ExternalEvent::Plan {
                entries: update["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|entry| ExternalPlanEntry {
                        content: entry["content"].as_str().unwrap_or_default().to_string(),
                        status: entry["status"].as_str().unwrap_or("pending").to_string(),
                    })
                    .collect(),
            },
            "current_mode_update" => {
                if let Some(mode) = update["currentModeId"].as_str() {
                    self.apply_mode(mode.to_string());
                }
                return;
            }
            "usage_update" => ExternalEvent::Usage {
                used: update["used"].as_u64().unwrap_or_default(),
                size: update["size"].as_u64().unwrap_or_default(),
            },
            "session_info_update" => {
                if let Some(title) = update["title"].as_str().filter(|title| !title.trim().is_empty()) {
                    manager.update_record(&self.record.id, |record| record.title = title.to_string());
                }
                return;
            }
            _ => return,
        };
        self.emit(event);
    }

    /// Remember what the agent said about a tool call, and publish again each
    /// pending request whose operation it changed. `new` starts the call over.
    fn update_tool_call(&self, update: &Value, new: bool, mut event: ExternalEvent) {
        let mut state = self.state.lock().unwrap();
        let id = tool_call_id(update);
        let known = id.filter(|_| !new).and_then(|id| state.tool_calls.remove(id));
        let mut call = known.unwrap_or_else(|| json!({"toolCallId": id}));
        merge(&mut call, update);
        if describe(&call).too_long() {
            abridge(&mut event, content_output(update).is_some());
        }
        self.publish(&mut state, event);
        let Some(id) = id else { return };
        state.tool_calls.insert(id.to_string(), call);
        for permission in state.permissions.iter_mut().filter(|permission| permission.explicit["toolCallId"] == id) {
            supersede(&mut permission.explicit, update);
        }
        for event in state.refresh(id) {
            self.publish(&mut state, event);
        }
    }

    async fn next_prompt(&self, conn: &Conn) -> Option<Queued> {
        loop {
            {
                let mut state = self.state.lock().unwrap();
                if state.closed {
                    return None;
                }
                if let Some(prompt) = state.queue.pop_front() {
                    state.running = true;
                    state.cancelling = false;
                    drop(state);
                    self.emit_queue();
                    self.emit_status();
                    return Some(prompt);
                }
            }
            tokio::select! {
                _ = self.wake.notified() => {}
                _ = conn.closed() => return None,
                _ = tokio::time::sleep(IDLE_TIMEOUT) => {
                    if self.events.receiver_count() == 0 {
                        return None;
                    }
                }
            }
        }
    }
}

fn is_card(event: &ExternalEvent, request_id: &str) -> bool {
    matches!(event, ExternalEvent::PermissionRequest(card) if card.request_id == request_id)
}

fn tool_call_id(call: &Value) -> Option<&str> {
    call["toolCallId"].as_str().filter(|id| !id.is_empty())
}

fn tool_call_event(id: &str, call: &Value) -> ExternalEvent {
    ExternalEvent::ToolCall {
        id: event_id(id),
        title: call["title"].as_str().unwrap_or("Tool").to_string(),
        kind: call["kind"].as_str().unwrap_or_default().to_string(),
        status: call["status"].as_str().unwrap_or("pending").to_string(),
        input: call.get("rawInput").cloned().unwrap_or(Value::Null),
    }
}

fn content_text(content: &Value) -> String {
    match content["type"].as_str() {
        Some("text") => content["text"].as_str().unwrap_or_default().to_string(),
        Some("resource_link") => content["uri"].as_str().unwrap_or_default().to_string(),
        Some("resource") => content["resource"]["text"].as_str().unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

/// The text of `content`, which is part of the described operation.
fn content_output(update: &Value) -> Option<String> {
    let mut output = String::new();
    for item in update["content"].as_array().into_iter().flatten() {
        match item["type"].as_str() {
            Some("content") => output.push_str(&content_text(&item["content"])),
            Some("diff") => {
                output.push_str(&format!("--- {}\n", item["path"].as_str().unwrap_or_default()));
                for line in item["oldText"].as_str().unwrap_or_default().lines() {
                    output.push_str(&format!("-{line}\n"));
                }
                for line in item["newText"].as_str().unwrap_or_default().lines() {
                    output.push_str(&format!("+{line}\n"));
                }
            }
            _ => {}
        }
    }
    (!output.is_empty()).then_some(output)
}

/// The text of `content`, or else the separate result of running the tool.
fn tool_output(update: &Value) -> Option<String> {
    content_output(update).or_else(|| {
        let raw = update.get("rawOutput").filter(|raw| !raw.is_null())?;
        let output = raw
            .as_str()
            .or_else(|| raw["content"].as_str())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| raw.to_string());
        (!output.is_empty()).then_some(output)
    })
}

fn choices(list: &Value, id_key: &str) -> Vec<ExternalChoice> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item[id_key].as_str()?.to_string();
            Some(ExternalChoice { name: item["name"].as_str().unwrap_or(&id).to_string(), id })
        })
        .collect()
}

async fn drive(manager: &Arc<Manager>, live: &Arc<Live>) -> Result<(), String> {
    let record = &live.record;
    let spec = find_agent(&record.agent).ok_or_else(|| format!("Unknown agent `{}`", record.agent))?;
    let command = resolve_command(&spec.command).ok_or_else(|| format!("{} is not installed", spec.name))?;
    live.emit(ExternalEvent::Reset);
    live.emit_status();

    let (conn, mut incoming) = Conn::spawn(&command, &spec.args, Path::new(&record.cwd))?;
    live.state.lock().unwrap().conn = Some(conn.clone());
    {
        let live = live.clone();
        let conn = conn.clone();
        let manager = manager.clone();
        tokio::spawn(async move {
            while let Some(incoming) = incoming.recv().await {
                let message = match incoming {
                    Incoming::Message(message) => message,
                    Incoming::Response(sender, result) => {
                        let _ = sender.send(result);
                        continue;
                    }
                };
                let method = message["method"].as_str().unwrap_or_default();
                match message.get("id").cloned() {
                    Some(id) => live.handle_request(&conn, id, method, &message["params"]),
                    None if method == "session/update" => live.handle_update(&manager, &message["params"]["update"]),
                    None => {}
                }
            }
        });
    }

    let init = conn
        .request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientInfo": {"name": "yuos-agent", "title": "Yu Agent", "version": env!("CARGO_PKG_VERSION")},
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}
            }),
        )
        .await?;
    let can_load = init["agentCapabilities"]["loadSession"].as_bool().unwrap_or(false);
    let cwd = record.cwd.clone();
    let session = match record
        .provider_session_id
        .clone()
        .filter(|_| can_load && record.has_prompted != Some(false))
    {
        Some(session) => {
            match conn
                .request("session/load", json!({"cwd": cwd, "mcpServers": [], "sessionId": session}))
                .await
            {
                Ok(result) => {
                    if record.has_prompted.is_none() {
                        manager.update_record(&record.id, |record| record.has_prompted = Some(true));
                    }
                    (session, result)
                }
                Err(error) if error.contains("no rollout found for thread id") => {
                    tracing::warn!(
                        session_id = %session,
                        "external agent history is missing; starting a fresh provider session"
                    );
                    live.state.lock().unwrap().tool_calls.clear();
                    let result = conn.request("session/new", json!({"cwd": cwd, "mcpServers": []})).await?;
                    let session = result["sessionId"].as_str().ok_or("The agent omitted its session ID")?.to_string();
                    let saved = session.clone();
                    manager.update_record(&record.id, |record| {
                        record.provider_session_id = Some(saved);
                        record.has_prompted = Some(false);
                    });
                    (session, result)
                }
                Err(error) => return Err(error),
            }
        }
        None => {
            let result = conn.request("session/new", json!({"cwd": cwd, "mcpServers": []})).await?;
            let session = result["sessionId"].as_str().ok_or("The agent omitted its session ID")?.to_string();
            let saved = session.clone();
            manager.update_record(&record.id, |record| record.provider_session_id = Some(saved));
            (session, result)
        }
    };
    let (session, result) = session;
    let models = choices(&result["models"]["availableModels"], "modelId");
    let current_model = result["models"]["currentModelId"].as_str().map(ToOwned::to_owned);
    let modes = choices(&result["modes"]["availableModes"], "id");
    let current_mode = result["modes"]["currentModeId"].as_str().map(ToOwned::to_owned);
    {
        let mut state = live.state.lock().unwrap();
        state.provider_session_id = Some(session.clone());
        state.models = models.clone();
        state.current_model = current_model.clone();
        state.modes = modes.clone();
        state.current_mode = current_mode.clone();
        state.ready = true;
    }
    if !models.is_empty() {
        live.emit(ExternalEvent::Models { available: models, current: current_model });
    }
    if !modes.is_empty() {
        live.emit(ExternalEvent::Modes { available: modes, current: current_mode });
    }
    live.emit_status();

    while let Some(Queued { request: prompt, .. }) = live.next_prompt(&conn).await {
        live.emit(ExternalEvent::UserMessage { text: prompt.text.clone(), images: prompt.attachments.len() });
        manager.update_record(&record.id, |record| record.has_prompted = Some(true));
        let mut blocks = Vec::new();
        if !prompt.text.is_empty() {
            blocks.push(json!({"type": "text", "text": prompt.text}));
        }
        for attachment in &prompt.attachments {
            blocks.push(json!({"type": "image", "mimeType": attachment.media_type, "data": attachment.data}));
        }
        let result = conn
            .request_unbounded("session/prompt", json!({"sessionId": session, "prompt": blocks}))
            .await;
        let mut reply = {
            let mut state = live.state.lock().unwrap();
            state.running = false;
            live.cancel_permissions(&mut state);
            state.reply.clone()
        };
        let waiting = live.has_delegated_prompt();
        manager.update_record(&record.id, |record| record.report = waiting);
        let mut kind = "finished";
        let event = match result {
            Ok(result) => {
                let stop_reason = result["stopReason"].as_str().unwrap_or("end_turn").to_string();
                if stop_reason == "cancelled" {
                    kind = "stopped";
                }
                if stop_reason != "end_turn" {
                    reply.push_str(&format!("\n\n[Turn ended: {stop_reason}]"));
                }
                ExternalEvent::TurnEnded { stop_reason }
            }
            Err(message) => {
                reply.push_str(&format!("\n\n[Turn failed: {message}]"));
                ExternalEvent::Error { message }
            }
        };
        if prompt.report {
            live.report(kind, if reply.trim().is_empty() { "[No reply]" } else { reply.trim() });
        }
        live.emit(event);
        live.emit_status();
    }
    Ok(())
}

// ------------------------------------------------------------- connection

type Reply = oneshot::Sender<Result<Value, String>>;
type Pending = Mutex<HashMap<u64, Reply>>;

/// What the agent sent, in order, so a turn's updates are handled before the
/// response that ends it.
enum Incoming {
    Message(Value),
    Response(Reply, Result<Value, String>),
}

fn parse_message(line: &[u8]) -> Option<Value> {
    serde_json::from_slice(line).ok()
}

struct Conn {
    writer: mpsc::UnboundedSender<Value>,
    pending: Arc<Pending>,
    next_id: AtomicU64,
    closed: watch::Receiver<bool>,
    child: Mutex<Option<Child>>,
}

impl Conn {
    fn spawn(command: &Path, args: &[String], cwd: &Path) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<Incoming>), String> {
        let mut child = Command::new(command)
            .args(args)
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("Unable to start {}: {error}", command.display()))?;
        let mut stdin = child.stdin.take().ok_or("Agent stdin is unavailable")?;
        let stdout = child.stdout.take().ok_or("Agent stdout is unavailable")?;
        let (writer, mut outgoing) = mpsc::unbounded_channel::<Value>();
        let (incoming_tx, incoming) = mpsc::unbounded_channel();
        let (closed_tx, closed) = watch::channel(false);
        let pending: Arc<Pending> = Arc::default();

        tokio::spawn(async move {
            while let Some(message) = outgoing.recv().await {
                let mut line = message.to_string().into_bytes();
                line.push(b'\n');
                if stdin.write_all(&line).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });

        let reader_pending = pending.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) if line.len() > MAX_LINE_BYTES => break,
                    Ok(_) => {}
                }
                let Some(message) = parse_message(&line) else {
                    continue;
                };
                if message.get("method").is_some() {
                    let _ = incoming_tx.send(Incoming::Message(message));
                } else if let Some(id) = message["id"].as_u64() {
                    let sender = reader_pending.lock().unwrap().remove(&id);
                    if let Some(sender) = sender {
                        let result = match message.get("error") {
                            Some(error) => {
                                let message = error["message"].as_str().unwrap_or("Agent request failed");
                                match error["data"]["details"].as_str() {
                                    Some(details) if !details.is_empty() => Err(format!("{message}: {details}")),
                                    _ => Err(message.to_string()),
                                }
                            }
                            None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                        };
                        let _ = incoming_tx.send(Incoming::Response(sender, result));
                    }
                }
            }
            for (_, sender) in reader_pending.lock().unwrap().drain() {
                let _ = sender.send(Err("The agent exited".into()));
            }
            let _ = closed_tx.send(true);
        });

        Ok((
            Arc::new(Self {
                writer,
                pending,
                next_id: AtomicU64::new(1),
                closed,
                child: Mutex::new(Some(child)),
            }),
            incoming,
        ))
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        match tokio::time::timeout(REQUEST_TIMEOUT, self.request_unbounded(method, params)).await {
            Ok(result) => result,
            Err(_) => Err(format!("The agent did not answer {method}")),
        }
    }

    async fn request_unbounded(&self, method: &str, params: Value) -> Result<Value, String> {
        if *self.closed.borrow() {
            return Err("The agent exited".into());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, sender);
        let _ = self.writer.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        receiver.await.unwrap_or_else(|_| Err("The agent exited".into()))
    }

    fn notify(&self, method: &str, params: Value) {
        let _ = self.writer.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn respond(&self, id: Value, result: Value) {
        let _ = self.writer.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn respond_error(&self, id: Value, code: i64, message: &str) {
        let _ = self
            .writer
            .send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
    }

    async fn closed(&self) {
        let mut closed = self.closed.clone();
        let _ = closed.wait_for(|closed| *closed).await;
    }

    fn kill(&self) {
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.start_kill();
        }
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/external_agents.rs"
    ));
}
