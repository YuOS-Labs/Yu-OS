//! @agent-file
//! Responsibility: expose owner-scoped Agent conversation CRUD, content search, and frontend identity projection.
//! Key dependencies: root-owned SessionMeta/state, the task session baseline, and owner memory reads.
//! Constraints: presentation UUIDs never authorize work; mutation accepts only canonical session IDs.

mod bindings;
pub(super) mod changes;
mod dto;
mod jobs;
mod owner_memory;

use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::agent::service::Store;
use crate::agentd::spawn::ROOT_OWNER_REFUSAL;
use crate::caps::Role;
use crate::session::{self, SessionId, SessionOrigin, SessionSource};

use self::dto::{
    Conversation, ConversationId, ConversationLookup, ConversationMetadata, ConversationResponse,
    CreateRequest, ForkRequest, GetRequest, ListRequest, ListResponse, PresentationId,
    RevertRequest, SearchRequest, SearchResponse, UpdateRequest,
};
use self::owner_memory::OwnerMemoryView;
use super::client_identity::ClientIdentity;

const PRESENTATION_NAMESPACE: &str = "conversation";
const DEFAULT_TITLE: &str = "New conversation";
pub(super) const BACKGROUND_PURPOSE_PREFIX: &str = "background task: ";
pub(super) const TASK_PURPOSE_PREFIX: &str = "agent task: ";
const DEFAULT_HISTORY_LIMIT: usize = 1_000;
const MAX_HISTORY_LIMIT: usize = 10_000;
const DEFAULT_LIST_LIMIT: usize = 100;
const MAX_LIST_LIMIT: usize = 1_000;
const MAX_TITLE_CHARS: usize = 128;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Presentation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    presentation_id: Option<PresentationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    inherited_tasks: Vec<bindings::TaskMembership>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    updated_at: Option<String>,
}

pub(super) fn create(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let request: CreateRequest = serde_json::from_value(params)
        .map_err(|err| format!("invalid conversation create: {err}"))?;
    let owner_uid = owner_uid(client)?;
    let title = request.title.map(validate_title).transpose()?;
    let store = Store::open_default().map_err(|err| err.to_string())?;
    let _context_lock = store.lock_context_admission().map_err(|err| err.to_string())?;
    if let Some(id) = request.workspace_id.as_deref() {
        crate::workspaces::association::active(owner_uid, id)?;
    }
    let owner_home = super::system_caps::verified_owner_home(owner_uid)?;
    let (_, value) = super::tasks::create_agent_session_with(
        "Agent conversation".to_string(),
        owner_uid,
        &owner_home,
        |sid| {
            session::update_meta(sid, |meta| {
                meta.workspace_id = request.workspace_id.clone();
            }).map_err(|err| err.to_string())?;
            let meta = session::get_meta(sid).map_err(|err| err.to_string())?;
            let presentation = Presentation {
                presentation_id: Some(derive_presentation_id(sid)),
                title: title.clone(),
                ..Presentation::default()
            };
            let value = conversation_response(
                &meta,
                presentation.clone(),
                OwnerMemoryView {
                    metadata: Default::default(),
                    history: Default::default(),
                },
                owner_uid,
            )?;
            write_presentation(sid, &presentation)?;
            Ok(value)
        },
    )?;
    Ok(value)
}

pub(super) fn get(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let request: GetRequest =
        serde_json::from_value(params).map_err(|err| format!("invalid conversation get: {err}"))?;
    let owner_uid = owner_uid(client)?;
    let lookup = ConversationLookup::parse(&request.id)?;
    let id = lookup_session(&lookup, owner_uid)?;
    let limit = bounded_limit(
        request.limit,
        DEFAULT_HISTORY_LIMIT,
        MAX_HISTORY_LIMIT,
        "history",
    )?;
    get_for_id(&id, owner_uid, limit)
}

pub(super) fn list(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let request: ListRequest = serde_json::from_value(params)
        .map_err(|err| format!("invalid conversation list: {err}"))?;
    let owner_uid = owner_uid(client)?;
    let limit = bounded_limit(request.limit, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT, "list")?;
    let mut conversations = visible_conversations(owner_uid, request.archived.unwrap_or(false))?;
    let total = conversations.len();
    let conversation_count =
        u64::try_from(total).map_err(|_| "conversation count is invalid".to_string())?;
    conversations.truncate(limit);
    response(ListResponse {
        conversations,
        conversation_count,
        conversations_truncated: total > limit,
    })
}

/// Content matches across the owner's listed conversations, most matching
/// messages first; equal counts keep the newer conversation first.
pub(super) fn search(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let request: SearchRequest = serde_json::from_value(params)
        .map_err(|err| format!("invalid conversation search: {err}"))?;
    let owner_uid = owner_uid(client)?;
    let query = request.query.trim().to_string();
    if query.is_empty() {
        return Err("conversation search query is empty".to_string());
    }
    let limit = bounded_limit(request.limit, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT, "search")?;
    let conversations = visible_conversations(owner_uid, request.archived.unwrap_or(false))?;
    let order = conversations
        .iter()
        .enumerate()
        .map(|(index, conversation)| (conversation.id.clone(), index))
        .collect::<std::collections::HashMap<_, _>>();
    let ids = conversations.into_iter().map(|conversation| conversation.id).collect();
    let mut results = owner_memory::search(owner_uid, ids, query)?;
    results.sort_by_key(|hit| (std::cmp::Reverse(hit.matches), order.get(&hit.id).copied()));
    results.truncate(limit);
    response(SearchResponse { results })
}

/// The owner's non-deleted conversations in one archive state, newest first.
fn visible_conversations(
    owner_uid: u32,
    archived: bool,
) -> Result<Vec<ConversationMetadata>, String> {
    let mut sessions = session::list().map_err(|err| err.to_string())?;
    sessions.retain(|meta| is_conversation(meta, owner_uid));
    let delegation_parents = if sessions.iter().any(is_delegated) {
        jobs::delegation_parents(owner_uid)?
    } else {
        Default::default()
    };
    let session_ids = sessions
        .iter()
        .map(|meta| meta.id.to_string())
        .collect::<Vec<_>>();
    let agent_paths = super::agents::conversation_paths(owner_uid, &session_ids)?;
    let summaries = owner_memory::read_summaries(owner_uid, session_ids)?;
    if summaries.len() != sessions.len() {
        return Err("owner memory summary count changed".to_string());
    }

    let mut conversations = Vec::with_capacity(sessions.len());
    for (meta, summary) in sessions.into_iter().zip(summaries) {
        if meta.purpose.starts_with(TASK_PURPOSE_PREFIX)
            && summary.metadata.updated_at_ms.is_none()
            && jobs::load(&meta.id, owner_uid)
                .map(|j| j.job_count == 0)
                .unwrap_or(false)
        {
            continue;
        }
        let presentation = read_listed_presentation(&meta.id)?;
        let mut metadata = presentation_metadata(&meta, presentation, summary.metadata)?;
        if let Some((parent, path)) = agent_paths.get(meta.id.as_str()) {
            if metadata.parent_id.is_none() {
                metadata.parent_id = Some(parent.clone());
            }
            metadata.agent_path = Some(path.clone());
        } else if metadata.parent_id.is_none() {
            metadata.parent_id = delegation_parents.get(meta.id.as_str()).cloned();
        }
        if metadata.agent_path.is_none() && metadata.parent_id.is_none() {
            metadata.agent_path = Some("/root".to_string());
        }
        conversations.push(metadata);
    }
    conversations.retain(|value| !value.deleted && value.archived == archived);
    conversations.sort_by(|left, right| {
        timestamp(&right.updated_at)
            .cmp(&timestamp(&left.updated_at))
            .then_with(|| right.id.cmp(&left.id))
    });
    Ok(conversations)
}

pub(super) fn update(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let request: UpdateRequest = serde_json::from_value(params)
        .map_err(|err| format!("invalid conversation update: {err}"))?;
    if request.title.is_none() && request.archived.is_none() && request.deleted.is_none() {
        return Err("conversation update requires a field to change".to_string());
    }
    let title = request.title.map(validate_title).transpose()?;
    let owner_uid = owner_uid(client)?;
    let id = ConversationId::parse(&request.id)?;
    let meta = owned_meta(&id, owner_uid)?;
    let store = Store::open_default().map_err(|err| err.to_string())?;
    let _guard = store
        .lock_idle_session(meta.id.as_str())
        .map_err(|err| err.to_string())?;
    let mut presentation = read_presentation(&meta.id)?;
    if presentation.presentation_id.is_none() {
        presentation.presentation_id = Some(derive_presentation_id(&meta.id));
    }
    if let Some(title) = title {
        presentation.title = Some(title);
    }
    if let Some(archived) = request.archived {
        presentation.archived = archived;
    }
    if let Some(deleted) = request.deleted {
        presentation.deleted = deleted;
    }
    presentation.updated_at = Some(Utc::now().to_rfc3339());
    let view = owner_memory::read_view(owner_uid, meta.id.to_string(), DEFAULT_HISTORY_LIMIT)?;
    let value = conversation_response(&meta, presentation.clone(), view, owner_uid)?;
    write_presentation(&meta.id, &presentation)?;
    Ok(value)
}

pub(super) fn fork(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let request: ForkRequest = serde_json::from_value(params)
        .map_err(|err| format!("invalid conversation fork: {err}"))?;
    let owner_uid = owner_uid(client)?;
    let id = ConversationId::parse(&request.id)?;
    owned_meta(&id, owner_uid)?;
    let store = Store::open_default().map_err(|err| err.to_string())?;
    let _guard = store
        .lock_idle_session(id.session_id().as_str())
        .map_err(|err| err.to_string())?;
    let parent = owned_meta(&id, owner_uid)?;
    let parent_presentation = read_presentation(&parent.id)?;
    if parent_presentation.deleted {
        return Err("restore the soft-deleted conversation before forking it".to_string());
    }
    let (memory, snapshot) =
        owner_memory::read_snapshot(owner_uid, parent.id.to_string(), request.before_user_turn)?;
    let inherited = bindings::verify_retained(
        &parent,
        &parent_presentation,
        &snapshot.bindings,
        snapshot.visible_count(),
        owner_uid,
    )
    .map_err(|error| format!("cannot fork task history: {error}"))?;
    let title = presentation_metadata(&parent, parent_presentation, memory)?.title;
    let owner_home = super::system_caps::verified_owner_home(owner_uid)?;
    let parent_id = parent.id.to_string();
    let (_, value) = super::tasks::create_agent_session_with(
        "Agent conversation".to_string(),
        owner_uid,
        &owner_home,
        |sid| {
            session::update_meta(sid, |meta| {
                meta.workspace_id = parent.workspace_id.clone();
                meta.activity_id = parent.activity_id.clone();
            }).map_err(|err| err.to_string())?;
            crate::workspaces::context_access::copy_constraints(&parent.id,sid)?;
            let presentation = Presentation {
                presentation_id: Some(derive_presentation_id(sid)),
                title: Some(title),
                parent_id: Some(parent_id),
                inherited_tasks: inherited.memberships,
                ..Presentation::default()
            };
            write_presentation(sid, &presentation)?;
            let view = if snapshot.is_empty() {
                OwnerMemoryView {
                    metadata: Default::default(),
                    history: Default::default(),
                }
            } else {
                owner_memory::install_snapshot(
                    owner_uid,
                    sid.to_string(),
                    snapshot,
                    DEFAULT_HISTORY_LIMIT,
                )?
            };
            let meta = session::get_meta(sid).map_err(|err| err.to_string())?;
            conversation_response(&meta, presentation, view, owner_uid)
        },
    )?;
    Ok(value)
}

pub(super) fn revert(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let request: RevertRequest = serde_json::from_value(params)
        .map_err(|err| format!("invalid conversation revert: {err}"))?;
    if request.user_turns == 0 {
        return Err("conversation revert user_turns must be greater than zero".to_string());
    }
    let owner_uid = owner_uid(client)?;
    let id = ConversationId::parse(&request.id)?;
    owned_meta(&id, owner_uid)?;
    let store = Store::open_default().map_err(|err| err.to_string())?;
    let _guard = store
        .lock_idle_session(id.session_id().as_str())
        .map_err(|err| err.to_string())?;
    let meta = owned_meta(&id, owner_uid)?;
    let presentation = read_presentation(&meta.id)?;
    if presentation.deleted {
        return Err("restore the soft-deleted conversation before reverting it".to_string());
    }
    let (current, retained) =
        owner_memory::read_revert_plan(owner_uid, meta.id.to_string(), request.user_turns)?;
    if current.revision != retained.revision {
        return Err("conversation history changed before revert validation".to_string());
    }
    bindings::verify(
        &meta,
        &presentation,
        &current.bindings,
        current.visible_count(),
        owner_uid,
    )
    .map_err(|error| format!("cannot revert task history: {error}"))?;
    bindings::verify_retained(
        &meta,
        &presentation,
        &retained.bindings,
        retained.visible_count(),
        owner_uid,
    )
    .map_err(|error| format!("cannot split retained task history: {error}"))?;
    let view = owner_memory::apply_revert(
        owner_uid,
        meta.id.to_string(),
        request.user_turns,
        Utc::now().timestamp_millis(),
        current.revision,
        DEFAULT_HISTORY_LIMIT,
    )?;
    conversation_response(&meta, presentation, view, owner_uid)
}

fn get_for_id(id: &ConversationId, owner_uid: u32, limit: usize) -> Result<Value, String> {
    let meta = owned_meta(id, owner_uid)?;
    let presentation = read_presentation(&meta.id)?;
    let view = owner_memory::read_view(owner_uid, meta.id.to_string(), limit)?;
    conversation_response(&meta, presentation, view, owner_uid)
}

fn conversation_response(
    meta: &session::SessionMeta,
    presentation: Presentation,
    view: OwnerMemoryView,
    owner_uid: u32,
) -> Result<Value, String> {
    let mut history = view.history;
    let mut execution = match bindings::verify(
        meta,
        &presentation,
        &history.bindings,
        history.message_count,
        owner_uid,
    ) {
        Ok(verified) => {
            bindings::annotate(&mut history);
            verified.jobs
        }
        Err(error) => {
            let mut execution = jobs::load(&meta.id, owner_uid)?;
            execution.mark_unverified(error);
            execution
        }
    };
    let visible_tasks = history.messages.iter().filter_map(|message| message.task_id.clone()).collect();
    jobs::enrich_presentations(&mut execution, owner_uid, &visible_tasks)?;
    let metadata = presentation_metadata(meta, presentation, view.metadata)?;
    response(ConversationResponse {
        conversation: Conversation {
            metadata,
            history,
            execution,
        },
    })
}

fn lookup_session(lookup: &ConversationLookup, owner_uid: u32) -> Result<ConversationId, String> {
    match lookup {
        ConversationLookup::Canonical(id) => {
            owned_meta(id, owner_uid)?;
            Ok(id.clone())
        }
        ConversationLookup::Presentation(presentation_id) => {
            let mut matches = Vec::new();
            for meta in session::list().map_err(|err| err.to_string())? {
                if !is_conversation(&meta, owner_uid) {
                    continue;
                }
                let presentation = read_listed_presentation(&meta.id)?;
                let candidate = presentation
                    .presentation_id
                    .unwrap_or_else(|| derive_presentation_id(&meta.id));
                if &candidate == presentation_id {
                    matches.push(ConversationId::parse(meta.id.as_str())?);
                }
            }
            match matches.len() {
                0 => Err(format!(
                    "conversation not found: {}",
                    presentation_id.as_str()
                )),
                1 => Ok(matches.remove(0)),
                _ => Err(format!(
                    "conversation presentation id is ambiguous: {}",
                    presentation_id.as_str()
                )),
            }
        }
    }
}

fn owned_meta(id: &ConversationId, owner_uid: u32) -> Result<session::SessionMeta, String> {
    let meta = session::get_meta(id.session_id())
        .map_err(|_| format!("conversation not found: {}", id.session_id()))?;
    if is_conversation(&meta, owner_uid) {
        Ok(meta)
    } else {
        Err(format!("conversation not found: {}", id.session_id()))
    }
}

fn is_delegated(meta: &session::SessionMeta) -> bool {
    meta.client.source == SessionSource::DelegatedAgent
}

/// Whether `id` is one of the owner's conversations that is not soft-deleted.
pub(crate) fn is_live_conversation(id: &SessionId, owner_uid: u32) -> bool {
    session::get_meta(id).is_ok_and(|meta| is_conversation(&meta, owner_uid))
        && read_presentation(id).is_ok_and(|presentation| !presentation.deleted)
}

fn is_conversation(meta: &session::SessionMeta, owner_uid: u32) -> bool {
    meta.owner_uid == Some(owner_uid)
        && meta.creator_runtime.as_deref() == Some("yuosd")
        && meta.role == Some(Role::Observer)
        && meta.origin == Some(SessionOrigin::SystemAgentTask)
        && meta.purpose != "temporary chat"
}

fn presentation_metadata(
    meta: &session::SessionMeta,
    presentation: Presentation,
    memory: crate::agent::memory::conversations::ConversationMetadata,
) -> Result<ConversationMetadata, String> {
    let created = timestamp(&meta.created_at)?;
    let mut updated = created;
    if let Some(value) = presentation.updated_at.as_deref() {
        updated = updated.max(timestamp(value)?);
    }
    if let Some(value) = memory.updated_at_ms {
        let memory_updated = Utc
            .timestamp_millis_opt(value)
            .single()
            .ok_or_else(|| format!("invalid conversation timestamp: {value}"))?;
        updated = updated.max(memory_updated);
    }
    let parent_id = presentation
        .parent_id
        .as_deref()
        .map(ConversationId::parse)
        .transpose()?
        .map(|id| id.session_id().to_string());
    // A delegated child's first prompt is fixed boilerplate; its brief is in the purpose.
    let memory_title = if is_delegated(meta) {
        None
    } else {
        memory.title.as_deref().and_then(automatic_title)
    };
    let purpose_title = if meta.purpose == "Agent conversation" {
        None
    } else {
        automatic_title(
            meta.purpose
                .strip_prefix(BACKGROUND_PURPOSE_PREFIX)
                .or_else(|| meta.purpose.strip_prefix(TASK_PURPOSE_PREFIX))
                .unwrap_or(&meta.purpose),
        )
    };
    Ok(ConversationMetadata {
        id: meta.id.to_string(),
        presentation_id: presentation
            .presentation_id
            .unwrap_or_else(|| derive_presentation_id(&meta.id)),
        title: presentation
            .title
            .or(memory_title)
            .or(purpose_title)
            .unwrap_or_else(|| crate::i18n::tr(DEFAULT_TITLE, "新对话").to_string()),
        created_at: created.to_rfc3339(),
        updated_at: updated.to_rfc3339(),
        archived: presentation.archived,
        deleted: presentation.deleted,
        parent_id,
        agent_path: None,
        workspace_id: meta.workspace_id.clone(),
        activity_id: meta.activity_id.clone(),
    })
}

fn derive_presentation_id(id: &SessionId) -> PresentationId {
    let mut hasher = Sha256::new();
    hasher.update(b"yuos-tui/thread/v1\0");
    hasher.update(id.as_str().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    PresentationId::from_uuid(uuid::Uuid::from_bytes(bytes))
}

fn read_presentation(id: &SessionId) -> Result<Presentation, String> {
    let mut presentation = read_stored_presentation(id)?;
    presentation.title = presentation.title.map(validate_title).transpose()?;
    Ok(presentation)
}

/// Presentation of one conversation among many being scanned. An invalid
/// stored title is dropped so the entry falls back to its automatic title
/// instead of failing the whole scan; every other field and error is kept.
fn read_listed_presentation(id: &SessionId) -> Result<Presentation, String> {
    let mut presentation = read_stored_presentation(id)?;
    presentation.title = presentation
        .title
        .and_then(|title| validate_title(title).ok());
    Ok(presentation)
}

fn read_stored_presentation(id: &SessionId) -> Result<Presentation, String> {
    let value = session::read_state(id, PRESENTATION_NAMESPACE).map_err(|err| err.to_string())?;
    if value.is_null() {
        Ok(Presentation::default())
    } else {
        serde_json::from_value(value)
            .map_err(|err| format!("invalid conversation presentation state for {id}: {err}"))
    }
}

fn write_presentation(id: &SessionId, value: &Presentation) -> Result<(), String> {
    session::write_state(
        id,
        PRESENTATION_NAMESPACE,
        serde_json::to_value(value).map_err(|err| err.to_string())?,
    )
    .map_err(|err| err.to_string())?;
    changes::saved();
    Ok(())
}

fn validate_title(value: String) -> Result<String, String> {
    let value = value.trim().to_string();
    if value.is_empty() {
        return Err("conversation title cannot be empty".to_string());
    }
    if value.chars().count() > MAX_TITLE_CHARS {
        return Err(format!(
            "conversation title exceeds {MAX_TITLE_CHARS} characters"
        ));
    }
    if value.chars().any(char::is_control) {
        return Err("conversation title cannot contain control characters".to_string());
    }
    Ok(value)
}

/// A displayable title from generated text or a task purpose, which were
/// never validated: control characters become spaces and the text is cut to
/// the title limit. `None` when nothing readable remains.
fn automatic_title(value: &str) -> Option<String> {
    let title = crate::agent::title::readable(value);
    let title = title
        .trim()
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect::<String>();
    let title = title.trim_end();
    (!title.is_empty()).then(|| title.to_string())
}

fn bounded_limit(
    value: Option<u32>,
    default: usize,
    maximum: usize,
    name: &str,
) -> Result<usize, String> {
    let value = value.map(|item| item as usize).unwrap_or(default);
    if value == 0 || value > maximum {
        return Err(format!(
            "conversation {name} limit must be within 1..={maximum}"
        ));
    }
    Ok(value)
}

fn owner_uid(client: &ClientIdentity) -> Result<u32, String> {
    let uid = client
        .uid
        .ok_or_else(|| "conversation command requires peer uid".to_string())?;
    if uid == 0 {
        return Err(ROOT_OWNER_REFUSAL.to_string());
    }
    Ok(uid)
}

fn timestamp(value: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .map_err(|err| format!("invalid conversation timestamp: {err}"))
}

fn response<T: Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    include!("../../test/unit/yuosd/conversations.rs");
}
