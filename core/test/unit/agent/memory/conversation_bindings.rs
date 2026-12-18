use super::*;
use crate::agent::trust::{LabeledSegment, SourceKind};

fn segment(kind: SourceKind) -> LabeledSegment {
    LabeledSegment::of(kind, "")
}

#[test]
fn interrupted_reply_replays_only_completed_speech() {
    let db = MemoryDb::open_in_memory().unwrap();
    let turn = db
        .record_task_user_message("session", "task", &segment(SourceKind::UserMessage), "prompt")
        .unwrap();
    db.record_task_message(
        &turn,
        "assistant",
        &segment(SourceKind::ModelResponse),
        "First sentence. Unheard sentence.",
    )
    .unwrap();

    db.replace_task_reply("session", "task", "First sentence.").unwrap();
    db.replace_task_reply("session", "task", "First sentence.").unwrap();
    let page = db.conversation_history_page("session", 20).unwrap();
    assert_eq!(page.messages.len(), 2);
    assert_eq!(page.messages[1].message.content, "First sentence.");
    let reply_id = page.messages[1].id;
    assert!(page.bindings.members.iter().any(|binding| {
        binding.message_id == reply_id
            && binding.task_id == "task"
            && binding.user_message_id == turn.user_message_id()
            && !binding.is_user_prompt
    }));
}

#[test]
fn interrupted_reply_without_completed_speech_has_no_assistant_row() {
    let db = MemoryDb::open_in_memory().unwrap();
    let turn = db
        .record_task_user_message("session", "task", &segment(SourceKind::UserMessage), "prompt")
        .unwrap();
    db.record_task_message(&turn, "assistant", &segment(SourceKind::ModelResponse), "Unheard.")
        .unwrap();
    db.replace_task_reply("session", "task", "").unwrap();
    let page = db.conversation_history_page("session", 20).unwrap();
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].message.content, "prompt");
}

#[test]
fn interrupted_reply_never_reorders_a_later_turn() {
    let db = MemoryDb::open_in_memory().unwrap();
    let user = segment(SourceKind::UserMessage);
    let model = segment(SourceKind::ModelResponse);
    let old = db.record_task_user_message("session", "old", &user, "first").unwrap();
    db.record_task_message(&old, "assistant", &model, "old reply").unwrap();
    db.record_task_user_message("session", "new", &user, "second").unwrap();

    assert!(db.replace_task_reply("session", "old", "old").is_err());
    assert_eq!(db.conversation_history_page("session", 20).unwrap().messages.len(), 3);
    assert!(db.replace_task_reply("session", "missing", "heard").is_err());
}

#[test]
fn interrupted_reply_keeps_ordered_tool_activity_without_unheard_text() {
    let db = MemoryDb::open_in_memory().unwrap();
    let turn = db
        .record_task_user_message("session", "task", &segment(SourceKind::UserMessage), "prompt")
        .unwrap();
    db.record_task_message(
        &turn,
        "assistant",
        &segment(SourceKind::ModelResponse),
        "Heard sentence. Unheard text.\n[tool_use:search] {}",
    )
    .unwrap();
    db.record_task_message(
        &turn,
        "user",
        &segment(SourceKind::BuiltinToolResult),
        "[tool_result] found",
    )
    .unwrap();
    db.replace_task_reply("session", "task", "Heard sentence.").unwrap();
    db.replace_task_reply("session", "task", "Heard sentence.").unwrap();

    let page = db.conversation_history_page("session", 20).unwrap();
    let content = page.messages.iter().map(|m| m.message.content.as_str()).collect::<Vec<_>>();
    assert_eq!(
        content,
        ["prompt", "[tool_use:search] {}", "[tool_result] found", "Heard sentence."]
    );
    assert_eq!(db.count_total().unwrap(), 6);
}

#[test]
fn task_messages_and_provenance_are_bound_transactionally() {
    let db = MemoryDb::open_in_memory().unwrap();
    let user = segment(SourceKind::UserMessage);
    let model = segment(SourceKind::ModelResponse);
    let tool = segment(SourceKind::BuiltinToolResult);
    let turn = db
        .record_task_user_message("session", "real-task", &user, "prompt")
        .unwrap();
    let assistant = db
        .record_task_message(&turn, "assistant", &model, "working")
        .unwrap();
    let result = db
        .record_task_message(&turn, "user", &tool, "[tool_result] done")
        .unwrap();

    let conn = db.lock_conn().unwrap();
    let mut statement = conn
        .prepare(
            "SELECT b.message_id, b.task_id, b.user_message_id, b.is_user_prompt,
                    m.trust_source
             FROM conversation_message_tasks AS b
             JOIN messages AS m ON m.id = b.message_id
             ORDER BY b.message_id",
        )
        .unwrap();
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();

    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].0, turn.user_message_id());
    assert_eq!(rows[1].0, assistant);
    assert_eq!(rows[2].0, result);
    assert!(rows[0].3);
    assert!(!rows[1].3);
    assert!(rows
        .iter()
        .all(|row| row.1 == "real-task" && row.2 == turn.user_message_id()));
    assert_eq!(rows[0].4, SourceKind::UserMessage.tag());
    assert_eq!(rows[1].4, SourceKind::ModelResponse.tag());
    assert_eq!(rows[2].4, SourceKind::BuiltinToolResult.tag());
}

#[test]
fn repeated_task_prompts_keep_one_outer_message_and_repair_old_duplicates() {
    let db = MemoryDb::open_in_memory().unwrap();
    let user = segment(SourceKind::UserMessage);

    let first = db
        .record_task_user_message("session", "task", &user, "original prompt")
        .unwrap();
    let resumed = db
        .record_task_user_message("session", "task", &user, "approval resume")
        .unwrap();
    let reply = db
        .record_task_message(
            &resumed,
            "assistant",
            &segment(SourceKind::ModelResponse),
            "resumed answer",
        )
        .unwrap();

    assert_eq!(resumed.user_message_id(), first.user_message_id());
    assert_ne!(resumed.message_id(), first.message_id());
    let state = super::state(&db.lock_conn().unwrap(), "session").unwrap();
    assert_eq!(
        state
            .members
            .iter()
            .filter(|binding| binding.is_user_prompt)
            .count(),
        1
    );
    assert!(state.members.iter().all(|binding| {
        binding.user_message_id == first.user_message_id()
            && binding.source_user_message_id == first.user_message_id()
    }));

    db.lock_conn()
        .unwrap()
        .execute(
            "UPDATE conversation_message_tasks
             SET user_message_id = ?1, source_user_message_id = ?1,
                 is_user_prompt = (message_id = ?1)
             WHERE message_id IN (?1, ?2)",
            rusqlite::params![resumed.message_id(), reply],
        )
        .unwrap();
    db.record_task_user_message("session", "task", &user, "next approval resume")
        .unwrap();

    let state = super::state(&db.lock_conn().unwrap(), "session").unwrap();
    assert_eq!(
        state
            .members
            .iter()
            .filter(|binding| binding.is_user_prompt)
            .count(),
        1
    );
    assert!(state.members.iter().all(|binding| {
        binding.user_message_id == first.user_message_id()
            && binding.source_user_message_id == first.user_message_id()
    }));
}

#[test]
fn failed_binding_insert_rolls_back_the_message() {
    let db = MemoryDb::open_in_memory().unwrap();
    db.lock_conn()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_task_binding
             BEFORE INSERT ON conversation_message_tasks
             BEGIN SELECT RAISE(ABORT, 'binding fixture failure'); END;",
        )
        .unwrap();

    let result = db.record_task_user_message(
        "session",
        "task",
        &segment(SourceKind::UserMessage),
        "not partially recorded",
    );
    assert!(result.is_err());
    assert_eq!(db.count_total().unwrap(), 0);
}

#[test]
fn changed_or_missing_outer_binding_refuses_child_messages() {
    let db = MemoryDb::open_in_memory().unwrap();
    let user = segment(SourceKind::UserMessage);
    let model = segment(SourceKind::ModelResponse);

    let changed = db
        .record_task_user_message("session", "task-one", &user, "first")
        .unwrap();
    db.lock_conn()
        .unwrap()
        .execute(
            "UPDATE conversation_message_tasks SET task_id = 'other'
             WHERE message_id = ?",
            [changed.user_message_id()],
        )
        .unwrap();
    assert!(matches!(
        db.record_task_message(&changed, "assistant", &model, "must not persist"),
        Err(MemoryError::InvalidRecording(_))
    ));

    let missing = db
        .record_task_user_message("session", "task-two", &user, "second")
        .unwrap();
    db.lock_conn()
        .unwrap()
        .execute(
            "DELETE FROM conversation_message_tasks WHERE message_id = ?",
            [missing.user_message_id()],
        )
        .unwrap();
    assert!(matches!(
        db.record_task_message(&missing, "assistant", &model, "must not persist"),
        Err(MemoryError::InvalidRecording(_))
    ));
    assert_eq!(db.count_total().unwrap(), 2);
}

#[test]
fn ordinary_history_clear_preserves_task_membership_evidence() {
    let db = MemoryDb::open_in_memory().unwrap();
    let turn = db
        .record_task_user_message(
            "session",
            "task",
            &segment(SourceKind::UserMessage),
            "prompt",
        )
        .unwrap();
    db.record_task_message(
        &turn,
        "assistant",
        &segment(SourceKind::ModelResponse),
        "answer",
    )
    .unwrap();

    assert_eq!(db.clear_session("session").unwrap(), 2);
    assert_eq!(db.count_total().unwrap(), 0);
    assert_eq!(
        db.lock_conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM conversation_message_tasks",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        2
    );
}

#[test]
fn invalid_task_or_session_identity_fails_before_insert() {
    let db = MemoryDb::open_in_memory().unwrap();
    let user = segment(SourceKind::UserMessage);

    assert!(matches!(
        db.record_task_user_message("session", "not a task", &user, "prompt"),
        Err(MemoryError::InvalidRecording(_))
    ));
    assert!(matches!(
        db.record_task_user_message("", "task", &user, "prompt"),
        Err(MemoryError::InvalidRecording(_))
    ));
    assert!(matches!(
        db.record_task_user_message(&"s".repeat(129), "task", &user, "prompt"),
        Err(MemoryError::InvalidRecording(_))
    ));
    assert_eq!(db.count_total().unwrap(), 0);
}

#[test]
fn writable_open_adds_binding_schema_to_an_existing_database() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("memory.db");
    {
        let db = MemoryDb::open(&path).unwrap();
        db.lock_conn()
            .unwrap()
            .execute_batch("DROP TABLE conversation_message_tasks;")
            .unwrap();
    }

    let db = MemoryDb::open(&path).unwrap();
    db.record_task_user_message(
        "session",
        "task",
        &segment(SourceKind::UserMessage),
        "prompt",
    )
    .unwrap();
}
