//! @agent-file
//! Responsibility: atomically bind persisted conversation rows to canonical Agent tasks.
//! Key dependencies: the canonical SQLite message store and immutable trust provenance.
//! Constraints: task membership survives ordinary message purges and never derives from text.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use super::sqlite_fts::{current_ts_ms, insert_labeled_message_at, MemoryDb, MemoryError};

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS conversation_message_tasks (
    message_id             INTEGER PRIMARY KEY,
    session_id             TEXT NOT NULL,
    task_id                TEXT NOT NULL,
    user_message_id        INTEGER NOT NULL,
    source_session_id      TEXT NOT NULL,
    source_message_id      INTEGER NOT NULL,
    source_user_message_id INTEGER NOT NULL,
    is_user_prompt         INTEGER NOT NULL CHECK(is_user_prompt IN (0, 1))
);
CREATE INDEX IF NOT EXISTS conversation_message_tasks_session
    ON conversation_message_tasks(session_id, task_id, message_id);
"#;

pub(crate) const MAX_BINDING_ROWS: usize = 20_000;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct MessageTaskBinding {
    pub(crate) message_id: i64,
    pub(crate) session_id: String,
    pub(crate) task_id: String,
    pub(crate) user_message_id: i64,
    pub(crate) source_session_id: String,
    pub(crate) source_message_id: i64,
    pub(crate) source_user_message_id: i64,
    pub(crate) is_user_prompt: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct BindingState {
    pub(crate) members: Vec<MessageTaskBinding>,
    pub(crate) excluded: Vec<MessageTaskBinding>,
    pub(crate) originals: Vec<MessageTaskBinding>,
    pub(crate) oversized: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct RecordedTaskTurn {
    session_id: String,
    task_id: String,
    user_message_id: i64,
    message_id: i64,
}

impl RecordedTaskTurn {
    pub(crate) fn user_message_id(&self) -> i64 {
        self.user_message_id
    }

    pub(crate) fn message_id(&self) -> i64 {
        self.message_id
    }
}

impl MemoryDb {
    pub(crate) fn record_task_user_message(
        &self,
        session_id: &str,
        task_id: &str,
        segment: &crate::agent::trust::LabeledSegment,
        content: &str,
    ) -> Result<RecordedTaskTurn, MemoryError> {
        validate_session_id(session_id)?;
        validate_task_id(task_id)?;

        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let prompt_count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM conversation_message_tasks
             WHERE session_id = ?1 AND source_session_id = ?1 AND task_id = ?2
               AND is_user_prompt = 1",
            params![session_id, task_id],
            |row| row.get(0),
        )?;
        let prompts = {
            let mut statement = tx.prepare(
                "SELECT binding.message_id, binding.user_message_id,
                        binding.source_message_id, binding.source_user_message_id,
                        messages.role
                 FROM conversation_message_tasks AS binding
                 JOIN messages ON messages.id = binding.message_id
                 WHERE binding.session_id = ?1 AND binding.source_session_id = ?1
                   AND binding.task_id = ?2 AND binding.is_user_prompt = 1
                 ORDER BY binding.message_id",
            )?;
            let rows = statement
                .query_map(params![session_id, task_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        if prompts.len() as i64 != prompt_count {
            return Err(MemoryError::InvalidRecording(
                "task prompt binding is missing its message".to_string(),
            ));
        }
        for (message_id, user_message_id, source_message_id, source_user_message_id, role) in
            &prompts
        {
            if *user_message_id != *message_id
                || *source_message_id != *message_id
                || *source_user_message_id != *message_id
                || role != "user"
            {
                return Err(MemoryError::InvalidRecording(
                    "task prompt binding has an invalid outer message".to_string(),
                ));
            }
        }
        let existing_user_message_id = prompts.first().map(|prompt| prompt.0);
        for prompt in prompts.iter().skip(1) {
            tx.execute(
                "UPDATE conversation_message_tasks
                 SET user_message_id = ?1, source_user_message_id = ?1, is_user_prompt = 0
                 WHERE session_id = ?2 AND source_session_id = ?2
                   AND task_id = ?3 AND user_message_id = ?4",
                params![existing_user_message_id, session_id, task_id, prompt.0],
            )?;
        }
        let message_id =
            insert_labeled_message_at(&tx, session_id, "user", segment, content, current_ts_ms())?;
        let user_message_id = existing_user_message_id.unwrap_or(message_id);
        insert_binding(
            &tx,
            message_id,
            session_id,
            task_id,
            user_message_id,
            existing_user_message_id.is_none(),
        )?;
        tx.commit()?;

        Ok(RecordedTaskTurn {
            session_id: session_id.to_string(),
            task_id: task_id.to_string(),
            user_message_id,
            message_id,
        })
    }

    pub(crate) fn record_task_message(
        &self,
        turn: &RecordedTaskTurn,
        role: &str,
        segment: &crate::agent::trust::LabeledSegment,
        content: &str,
    ) -> Result<i64, MemoryError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let outer = binding(&tx, turn.user_message_id)?.ok_or_else(|| {
            MemoryError::InvalidRecording("task user-message binding disappeared".to_string())
        })?;
        if !outer.is_user_prompt
            || outer.session_id != turn.session_id
            || outer.task_id != turn.task_id
            || outer.user_message_id != turn.user_message_id
            || outer.source_session_id != turn.session_id
            || outer.source_message_id != turn.user_message_id
            || outer.source_user_message_id != turn.user_message_id
        {
            return Err(MemoryError::InvalidRecording(
                "task user-message binding changed".to_string(),
            ));
        }

        let message_id = insert_labeled_message_at(
            &tx,
            &turn.session_id,
            role,
            segment,
            content,
            current_ts_ms(),
        )?;
        insert_binding(
            &tx,
            message_id,
            &turn.session_id,
            &turn.task_id,
            turn.user_message_id,
            false,
        )?;
        tx.commit()?;
        Ok(message_id)
    }

    /// Replays an interrupted voice reply as only what the user heard
    /// (Pipecat `LLMAssistantAggregator` on interruption): the task's
    /// unplayed assistant text leaves replay without dropping tool activity.
    pub(crate) fn replace_task_reply(
        &self,
        session_id: &str,
        task_id: &str,
        spoken: &str,
    ) -> Result<(), MemoryError> {
        validate_session_id(session_id)?;
        validate_task_id(task_id)?;

        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let Some(user_message_id) = tx
            .query_row(
                "SELECT message_id FROM conversation_message_tasks
                 WHERE session_id = ?1 AND source_session_id = ?1 AND task_id = ?2
                   AND is_user_prompt = 1
                 ORDER BY message_id DESC LIMIT 1",
                params![session_id, task_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
        else {
            return if spoken.is_empty() {
                Ok(())
            } else {
                Err(MemoryError::InvalidRecording(
                    "spoken reply has no recorded task prompt".to_string(),
                ))
            };
        };
        let filter = super::conversations::active_replay_filter(&tx)?;
        let newer_prompt: bool = tx.query_row(
            &format!(
                "SELECT EXISTS(
                    SELECT 1 FROM messages
                    JOIN conversation_message_tasks AS binding ON binding.message_id = messages.id
                    WHERE binding.session_id = ?1 AND binding.is_user_prompt = 1
                      AND messages.id > ?2 {filter}
                )"
            ),
            params![session_id, user_message_id],
            |row| row.get(0),
        )?;
        if newer_prompt {
            return Err(MemoryError::InvalidRecording(
                "spoken reply is not the latest conversation turn".to_string(),
            ));
        }
        let rows = {
            let mut statement = tx.prepare(&format!(
                "SELECT messages.id, messages.role, messages.content FROM messages
                 JOIN conversation_message_tasks AS binding ON binding.message_id = messages.id
                 WHERE binding.session_id = ?1 AND binding.task_id = ?2
                   AND binding.is_user_prompt = 0 {filter}
                 ORDER BY messages.ts_ms, messages.id"
            ))?;
            let rows = statement
                .query_map(params![session_id, task_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let retained = rows
            .iter()
            .map(|(_, role, content)| {
                if role != "assistant" {
                    return content.clone();
                }
                content
                    .lines()
                    .filter(|line| {
                        line.trim_start().starts_with("[tool_use:")
                            && !super::history::parse_stored_content(line).tool_calls.is_empty()
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect::<Vec<_>>();
        let mixed = rows
            .iter()
            .zip(&retained)
            .any(|((_, role, original), kept)| role == "assistant" && !kept.is_empty() && kept != original);
        let mut text_rows = rows
            .iter()
            .zip(&retained)
            .filter_map(|((_, role, original), kept)| {
                (role == "assistant" && kept.is_empty()).then_some(original)
            });
        if !mixed
            && text_rows.next().is_some_and(|text| text == spoken)
            && text_rows.next().is_none()
        {
            return Ok(());
        }
        let now = current_ts_ms();
        for ((message_id, role, _), kept) in rows.iter().zip(&retained) {
            if !mixed && (role != "assistant" || !kept.is_empty()) {
                continue;
            }
            tx.execute(
                "INSERT OR IGNORE INTO conversation_replay_exclusions(
                     message_id, session_id, reverted_at_ms
                 ) VALUES (?, ?, ?)",
                params![message_id, session_id, now],
            )?;
            if role != "assistant" || !kept.is_empty() {
                // Copy in replay order so equal timestamps cannot separate a
                // retained tool call from its result. Originals remain inspectable.
                tx.execute(
                    "INSERT INTO messages
                         (session_id, role, content, ts_ms, trust_class, trust_source, trust_lineage)
                     SELECT session_id, role, ?1, ts_ms, trust_class, trust_source, trust_lineage
                     FROM messages WHERE id = ?2",
                    params![kept, message_id],
                )?;
                insert_binding(
                    &tx, tx.last_insert_rowid(), session_id, task_id, user_message_id, false,
                )?;
            }
        }
        if !spoken.is_empty() {
            let segment = crate::agent::trust::LabeledSegment::of(
                crate::agent::trust::SourceKind::ModelResponse,
                "",
            );
            let message_id =
                insert_labeled_message_at(&tx, session_id, "assistant", &segment, spoken, now)?;
            insert_binding(&tx, message_id, session_id, task_id, user_message_id, false)?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn validate_session_id(value: &str) -> Result<(), MemoryError> {
    if value.is_empty() || value.len() > 128 {
        return Err(MemoryError::InvalidRecording(
            "invalid task session identity".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_task_id(value: &str) -> Result<(), MemoryError> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(MemoryError::InvalidRecording(
            "invalid explicit task id".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn state(conn: &Connection, session_id: &str) -> rusqlite::Result<BindingState> {
    if !table_exists(conn)? {
        return Ok(BindingState::default());
    }
    let filter = super::conversations::active_replay_filter(conn)?;
    let mut statement = conn.prepare(&format!(
        "SELECT binding.message_id, binding.session_id, binding.task_id,
                binding.user_message_id, binding.source_session_id,
                binding.source_message_id, binding.source_user_message_id,
                binding.is_user_prompt
         FROM messages
         JOIN conversation_message_tasks AS binding ON binding.message_id = messages.id
         WHERE messages.session_id = ? AND messages.role <> 'injected'
           AND messages.role <> 'system'
           {filter}
         ORDER BY messages.ts_ms, messages.id
         LIMIT {}",
        MAX_BINDING_ROWS + 1
    ))?;
    let members = statement
        .query_map([session_id], decode)?
        .collect::<Result<Vec<_>, _>>()?;
    let mut statement = conn.prepare(&format!(
        "SELECT message_id, session_id, task_id, user_message_id, source_session_id,
                source_message_id, source_user_message_id, is_user_prompt
         FROM conversation_message_tasks
         WHERE session_id = ?1 AND source_session_id = ?1
         ORDER BY message_id
         LIMIT {}",
        MAX_BINDING_ROWS + 1
    ))?;
    let originals = statement
        .query_map([session_id], decode)?
        .collect::<Result<Vec<_>, _>>()?;
    let excluded = if super::conversations::has_replay_exclusions(conn)? {
        let mut statement = conn.prepare(&format!(
            "SELECT binding.message_id, binding.session_id, binding.task_id,
                    binding.user_message_id, binding.source_session_id,
                    binding.source_message_id, binding.source_user_message_id,
                    binding.is_user_prompt
             FROM conversation_replay_exclusions AS exclusion
             JOIN messages ON messages.id = exclusion.message_id
             JOIN conversation_message_tasks AS binding
               ON binding.message_id = messages.id
             WHERE exclusion.session_id = ? AND messages.session_id = ?
             ORDER BY messages.ts_ms, messages.id
             LIMIT {}",
            MAX_BINDING_ROWS + 1
        ))?;
        let rows = statement
            .query_map(params![session_id, session_id], decode)?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    } else {
        Vec::new()
    };
    Ok(BindingState {
        oversized: members.len() > MAX_BINDING_ROWS
            || excluded.len() > MAX_BINDING_ROWS
            || originals.len() > MAX_BINDING_ROWS,
        members,
        excluded,
        originals,
    })
}

fn table_exists(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(
             SELECT 1 FROM sqlite_schema
             WHERE type = 'table' AND name = 'conversation_message_tasks'
         )",
        [],
        |row| row.get(0),
    )
}

fn binding(conn: &Connection, message_id: i64) -> rusqlite::Result<Option<MessageTaskBinding>> {
    conn.query_row(
        "SELECT binding.message_id, binding.session_id, binding.task_id,
                binding.user_message_id,
                binding.source_session_id, binding.source_message_id,
                binding.source_user_message_id, binding.is_user_prompt
         FROM conversation_message_tasks AS binding
         JOIN messages ON messages.id = binding.message_id
         WHERE binding.message_id = ? AND messages.session_id = binding.session_id",
        [message_id],
        decode,
    )
    .optional()
}

fn decode(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageTaskBinding> {
    Ok(MessageTaskBinding {
        message_id: row.get(0)?,
        session_id: row.get(1)?,
        task_id: row.get(2)?,
        user_message_id: row.get(3)?,
        source_session_id: row.get(4)?,
        source_message_id: row.get(5)?,
        source_user_message_id: row.get(6)?,
        is_user_prompt: row.get(7)?,
    })
}

fn insert_binding(
    conn: &Connection,
    message_id: i64,
    session_id: &str,
    task_id: &str,
    user_message_id: i64,
    is_user_prompt: bool,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO conversation_message_tasks(
             message_id, session_id, task_id, user_message_id, source_session_id,
             source_message_id, source_user_message_id, is_user_prompt
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            message_id,
            session_id,
            task_id,
            user_message_id,
            session_id,
            message_id,
            user_message_id,
            is_user_prompt
        ],
    )?;
    Ok(())
}

pub(crate) fn insert_copied_binding(
    conn: &Connection,
    binding: &MessageTaskBinding,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO conversation_message_tasks(
             message_id, session_id, task_id, user_message_id, source_session_id,
             source_message_id, source_user_message_id, is_user_prompt
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            binding.message_id,
            binding.session_id,
            binding.task_id,
            binding.user_message_id,
            binding.source_session_id,
            binding.source_message_id,
            binding.source_user_message_id,
            binding.is_user_prompt
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    include!("../../../test/unit/agent/memory/conversation_bindings.rs");
}
