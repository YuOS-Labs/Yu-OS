//! @agent-file
//! Responsibility: summarize the system operation journal and failed Agent tool calls by day and embed them for semantic recall.
//! Key dependencies: system_journal reads, the owner's memory database, embedding model and SemanticStore.
//! Constraints: an owner sees only their own records, and work in a Workspace no other Workspace's tasks; the sources keep the details, an entry says where to read them.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use serde_json::Value;
use yuos_embed::{
    local::MAX_INPUTS, EmbedRequest, EmbedResponse, EmbedUsage, Embedder, SemanticError,
    SemanticStore,
};

use super::routes::{Command, Kind};
use super::system_journal::{self, Filter};

const REFRESH_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// Days written in one pass, so that a long history fills in gradually.
const DAYS_PER_PASS: usize = 4;

const MAX_ROWS: usize = 8192;
const MAX_KEY_CHARS: usize = 128;
const MAX_DETAILS: usize = 8;
const MAX_DETAIL_CHARS: usize = 160;
const MAX_SESSIONS: usize = 10;

/// Starts the key of an entry about one Workspace's tasks: its id follows.
const WORKSPACE_KEY: &str = "workspace/";

/// Record fields worth searching for, besides the request parameters.
const DETAIL_FIELDS: &[&str] = &[
    "scope",
    "target_resource",
    "decision",
    "reason",
    "hint",
    "outcome",
    "duration",
    "mode",
    "risk",
    "notification_source",
    "notification_kind",
    "severity",
    "state",
    "status",
    "execution_phase",
    "provider",
    "model",
    "client_source",
    "phase",
    "detail",
];

/// Records of one day that did the same thing with the same outcome.
struct Group {
    what: String,
    source: String,
    operation: String,
    ok: bool,
    first: DateTime<Utc>,
    last: DateTime<Utc>,
    count: u64,
    details: BTreeSet<String>,
}

struct Entry {
    key: String,
    /// When and how often. Kept out of the vector, so that a repeat of
    /// something known costs no inference.
    seen: String,
    meaning: String,
}

pub(super) fn path(owner: u32) -> PathBuf {
    crate::paths::yuosd_user_agent_state_dir(owner).join("log-index.db")
}

/// Whether work in `workspace` may read an entry. Another Workspace's tasks are
/// hidden from it; work outside any Workspace reads everything.
pub(super) fn visible_in(key: &str, workspace: Option<&str>) -> bool {
    let about = key
        .strip_prefix(WORKSPACE_KEY)
        .and_then(|rest| rest.split('/').next());
    workspace.is_none() || about.is_none() || about == workspace
}

pub(super) fn spawn() {
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(5 * 60)).await;
        loop {
            for owner in super::server::routed_owner_uids() {
                let has_agent = crate::paths::yuosd_user_agent_state_dir(owner).is_dir();
                if owner == 0 || !has_agent {
                    continue;
                }
                if let Err(error) = refresh(owner).await {
                    tracing::warn!(owner, %error, "system log index refresh failed");
                }
            }
            tokio::time::sleep(REFRESH_INTERVAL).await;
        }
    });
}

/// Write the newest days that are missing or were still running when last
/// written.
async fn refresh(owner: u32) -> Result<(), String> {
    let home = super::system_caps::verified_owner_home(owner)?;
    let config = crate::config::load_for_home(&home);
    let Some(embedder) =
        crate::ai::model_service::build_system_embedder(&config.embed, &config.agent, Some(owner))?
    else {
        return Ok(());
    };
    let Some(first) = system_journal::first_day()? else {
        return Ok(());
    };
    let today = Utc::now().date_naive();
    let days = with_store(owner, move |store| {
        let mut days = Vec::new();
        for ago in 0..=(today - first).num_days() {
            let day = today - chrono::Duration::days(ago);
            let settled = store
                .list(Some(&namespace(day)), 1)?
                .first()
                .is_some_and(|row| row.ts_ms >= end_of(day).timestamp_millis());
            if !settled {
                days.push(day);
            }
            if days.len() == DAYS_PER_PASS {
                break;
            }
        }
        Ok(days)
    })?;
    for day in days {
        write_day(owner, &home, embedder.as_ref(), day).await?;
    }
    Ok(())
}

async fn write_day(
    owner: u32,
    home: &Path,
    embedder: &dyn Embedder,
    day: NaiveDate,
) -> Result<(), String> {
    let entries = tokio::task::spawn_blocking(move || describe(owner, day))
        .await
        .map_err(|error| error.to_string())??;
    let (mut model, rows) = with_store(owner, move |store| {
        Ok((
            store.pinned_model()?,
            store.list(Some(&namespace(day)), MAX_ROWS)?,
        ))
    })?;
    let mut vectors: HashMap<String, Vec<f32>> = rows
        .into_iter()
        .filter_map(|row| {
            let (_, meaning) = row.text.split_once('\n')?;
            Some((meaning.to_string(), row.embedding))
        })
        .collect();
    let new: Vec<String> = entries
        .iter()
        .filter(|entry| !vectors.contains_key(&entry.meaning))
        .map(|entry| entry.meaning.clone())
        .collect();
    for inputs in new.chunks(MAX_INPUTS) {
        let request = EmbedRequest {
            inputs: inputs.to_vec(),
        };
        let response =
            crate::paths::with_user_override(owner, home.to_path_buf(), embedder.embed(request))
                .await
                .map_err(|error| error.to_string())?;
        if model.as_ref().is_some_and(|known| *known != response.model) {
            // Vectors of two models do not compare: start over with the new one.
            return with_store(owner, |store| store.clear_all().map(|_| ()));
        }
        vectors.extend(inputs.iter().cloned().zip(response.embeddings));
        model = Some(response.model);
    }
    let embeddings = entries
        .iter()
        .map(|entry| vectors.get(&entry.meaning).cloned())
        .collect::<Option<Vec<_>>>()
        .ok_or("the embedding model returned too few vectors")?;
    let response = EmbedResponse {
        dim: embeddings.first().map_or(0, Vec::len),
        embeddings,
        model: model.unwrap_or_default(),
        usage: EmbedUsage::default(),
    };
    let records: Vec<(String, String)> = entries
        .into_iter()
        .map(|entry| (entry.key, format!("{}\n{}", entry.seen, entry.meaning)))
        .collect();
    with_store(owner, move |store| {
        store.replace_namespace(&namespace(day), &records, response)
    })
}

/// One entry for the day as a whole, then one per kind of operation.
fn describe(owner: u32, day: NaiveDate) -> Result<Vec<Entry>, String> {
    let filter = Filter {
        owner_uid: Some(owner),
        since: Some(start_of(day)),
        until: Some(end_of(day)),
        ..Filter::default()
    };
    let (mut total, mut failed) = (0u64, 0u64);
    let mut groups = BTreeMap::<String, Group>::new();
    system_journal::scan(&filter, |at, record| {
        let ok = record["ok"] == true;
        total += 1;
        failed += u64::from(!ok);
        let source = text(&record, "/source");
        let operation = text(&record, "/operation");
        if ok && routine(source, operation) {
            return true;
        }
        // A refused request is filed under its failure class, not its command.
        let name = match text(&record, "/request/command") {
            "" => operation,
            command => command,
        };
        let outcome = [
            name,
            if ok { "succeeded" } else { "failed" },
            text(&record, "/error/code"),
            text(&record, "/error/class"),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
        let mut key = format!("{source}/{}", outcome.join("/"));
        if let Some(workspace) = record["workspace_id"].as_str() {
            key.insert_str(0, &format!("{WORKSPACE_KEY}{workspace}/"));
        }
        let group = groups
            .entry(key.chars().take(MAX_KEY_CHARS).collect())
            .or_insert_with(|| Group {
                what: outcome.join(" "),
                source: source.to_string(),
                operation: operation.to_string(),
                ok,
                first: at,
                last: at,
                count: 0,
                details: BTreeSet::new(),
            });
        // The scan runs from newest to oldest.
        group.first = at;
        group.count += 1;
        if group.details.len() < MAX_DETAILS {
            let details = details(&record);
            if !details.is_empty() {
                group.details.insert(details);
            }
        }
        true
    })?;

    let mut failures: Vec<&Group> = groups.values().filter(|group| !group.ok).collect();
    failures.sort_by_key(|group| Reverse(group.count));
    let failures = failures
        .iter()
        .take(10)
        .map(|group| format!("{} ({} times)", group.what, group.count))
        .collect::<Vec<_>>()
        .join(", ");
    let mut overview =
        format!("{day} system log overview: {total} operations recorded, {failed} of them failed.");
    if !failures.is_empty() {
        overview.push_str(&format!(" Most frequent failures: {failures}."));
    }
    let mut entries = vec![Entry {
        key: "overview".to_string(),
        seen: format!("Whole day, as of {}.", stamp(Utc::now())),
        meaning: overview,
    }];
    entries.extend(groups.into_iter().map(|(key, group)| {
        let mut meaning = format!(
            "{day} system log: {}. Source {}, operation {}.",
            group.what, group.source, group.operation
        );
        if !group.details.is_empty() {
            let details = group.details.into_iter().collect::<Vec<_>>().join("; ");
            meaning.push_str(&format!(" Details: {details}."));
        }
        Entry {
            key,
            seen: format!(
                "{} times, from {} to {}.",
                group.count,
                stamp(group.first),
                stamp(group.last)
            ),
            meaning,
        }
    }));
    entries.extend(failed_tools(owner, day)?);
    Ok(entries)
}

/// One entry per Agent tool that failed, across all Workspaces. It names the
/// sessions and quotes nothing: `yu_recall` decides who may read them.
fn failed_tools(owner: u32, day: NaiveDate) -> Result<Vec<Entry>, String> {
    let calls = super::memory::run_as_owner(owner, move |path| {
        let Some(db) = super::memory::open_owner_db(&path, owner)? else {
            return Ok(Vec::new());
        };
        db.failed_tool_calls(
            start_of(day).timestamp_millis(),
            end_of(day).timestamp_millis(),
        )
        .map_err(|error| error.to_string())
    })?;
    let mut tools = BTreeMap::<String, Vec<(String, i64)>>::new();
    for (tool, session, at) in calls {
        tools.entry(tool).or_default().push((session, at));
    }
    let at = |call: Option<&(String, i64)>| {
        call.and_then(|(_, at)| DateTime::from_timestamp_millis(*at))
            .map(stamp)
            .unwrap_or_default()
    };
    Ok(tools
        .into_iter()
        .map(|(tool, calls)| {
            let mut sessions = Vec::<&str>::new();
            for (session, _) in &calls {
                if sessions.len() < MAX_SESSIONS && !sessions.contains(&session.as_str()) {
                    sessions.push(session);
                }
            }
            Entry {
                key: format!("tool/{tool}").chars().take(MAX_KEY_CHARS).collect(),
                seen: format!(
                    "{} times, from {} to {}. Read input and error with yu_recall tools, \
                     failed true, session_id {}.",
                    calls.len(),
                    at(calls.last()),
                    at(calls.first()),
                    sessions.join(" or ")
                ),
                meaning: format!("{day} Agent tool {tool} failed."),
            }
        })
        .collect())
}

/// Successful reads and journal pointers: most of the volume, and nothing
/// happened.
fn routine(source: &str, operation: &str) -> bool {
    source == "session.journal.mutation"
        || (source == "yuosd.request"
            && Command::parse(operation).is_some_and(|command| command.route().kind == Kind::Query))
}

fn details(record: &Value) -> String {
    let fields = std::iter::once(("error", &record["error"]["text"]))
        .chain(DETAIL_FIELDS.iter().map(|field| (*field, &record[*field])));
    let params = record
        .pointer("/request/params")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.as_str(), value))
        // Identifiers of one session or task say nothing about the others.
        .filter(|(name, _)| {
            *name == "app_id" || !(matches!(*name, "id" | "session") || name.ends_with("_id"))
        });
    fields
        .chain(params)
        .filter_map(|(name, value)| Some(format!("{name} {}", scalar(value)?)))
        .collect::<Vec<_>>()
        .join(", ")
        .chars()
        .take(MAX_DETAIL_CHARS)
        .collect()
}

/// The text of a plain value, or of a `{kind, value}` scope.
fn scalar(value: &Value) -> Option<String> {
    match value.get("value").unwrap_or(value) {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn text<'a>(record: &'a Value, pointer: &str) -> &'a str {
    record
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn with_store<T: Send + 'static>(
    owner: u32,
    work: impl FnOnce(SemanticStore) -> Result<T, SemanticError> + Send + 'static,
) -> Result<T, String> {
    super::memory::run_as_owner(owner, move |_| {
        SemanticStore::open(path(owner), None)
            .and_then(work)
            .map_err(|error| error.to_string())
    })
}

fn namespace(day: NaiveDate) -> String {
    format!("log/{day}")
}

fn start_of(day: NaiveDate) -> DateTime<Utc> {
    day.and_time(NaiveTime::MIN).and_utc()
}

fn end_of(day: NaiveDate) -> DateTime<Utc> {
    start_of(day) + chrono::Duration::days(1)
}

fn stamp(at: DateTime<Utc>) -> String {
    at.format("%FT%TZ").to_string()
}
