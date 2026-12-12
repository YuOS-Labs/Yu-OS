//! EventKit-style OS Calendar & Task write surface for Yu OS Apps.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::BridgeError;

#[derive(Debug, Clone, Default)]
pub struct EventDraft<'a> {
    pub title: &'a str,
    pub start: &'a str,
    pub end: Option<&'a str>,
    pub description: Option<&'a str>,
    pub location: Option<&'a str>,
}

#[derive(Debug, Clone, Default)]
pub struct TaskDraft<'a> {
    pub title: &'a str,
    pub notes: Option<&'a str>,
    pub due: Option<&'a str>,
    pub priority: Option<&'a str>,
    pub today: Option<bool>,
    pub tags: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreatedCalendarItem {
    pub created: bool,
    pub kind: String,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub object: Value,
}

fn write_item(payload: Value) -> Result<CreatedCalendarItem, BridgeError> {
    let encoded = payload.to_string();
    if encoded.len() > 64 * 1024 {
        return Err(BridgeError::Decode {
            app: "__calendar_write".into(),
            verb: "write".into(),
            message: "Calendar write request exceeds 64 KiB".into(),
        });
    }
    let raw = crate::yu_call_json_with_stdin(
        "__calendar_write",
        "write",
        ["__calendar_write"],
        encoded.as_bytes(),
    )?;
    serde_json::from_value(raw).map_err(|e| BridgeError::Decode {
        app: "__calendar_write".into(),
        verb: "decode".into(),
        message: e.to_string(),
    })
}

pub fn create_event(draft: EventDraft<'_>) -> Result<CreatedCalendarItem, BridgeError> {
    let mut payload = json!({
        "kind": "event",
        "title": draft.title,
        "start": draft.start,
    });
    if let Some(end) = draft.end {
        payload["end"] = json!(end);
    }
    if let Some(desc) = draft.description {
        payload["description"] = json!(desc);
    }
    if let Some(loc) = draft.location {
        payload["location"] = json!(loc);
    }
    write_item(payload)
}

pub fn create_task(draft: TaskDraft<'_>) -> Result<CreatedCalendarItem, BridgeError> {
    let mut payload = json!({
        "kind": "task",
        "title": draft.title,
    });
    if let Some(notes) = draft.notes {
        payload["description"] = json!(notes);
    }
    if let Some(due) = draft.due {
        payload["due"] = json!(due);
    }
    if let Some(priority) = draft.priority {
        payload["priority"] = json!(priority);
    }
    if let Some(today) = draft.today {
        payload["today"] = json!(today);
    }
    if let Some(tags) = draft.tags {
        payload["tags"] = json!(tags);
    }
    write_item(payload)
}
