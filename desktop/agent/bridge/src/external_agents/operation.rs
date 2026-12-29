//! The exact description of the operation behind a permission request, and
//! which devices can show all of it.

use serde::Serialize;
use serde_json::Value;
use yuos_agent_protocol::{ExternalReview, ExternalReviewReason, external_operation_sha256};

const MAX_COMPUTER_BYTES: usize = 1024 * 1024;
const MAX_PHONE_BYTES: usize = 32 * 1024;
const MAX_PHONE_FIELDS: usize = 256;
const MAX_PHONE_ID_BYTES: usize = 256;
const MAX_PHONE_KIND_BYTES: usize = 64;
const MAX_TITLE_BYTES: usize = 1024;

#[derive(Serialize)]
struct Field {
    name: String,
    value: String,
}

/// The field order here is the order of the hashed bytes.
#[derive(Serialize)]
struct Description<'a> {
    tool_call_id: &'a str,
    kind: &'a str,
    title: &'a str,
    fields: &'a [Field],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Operation {
    /// At most [`MAX_TITLE_BYTES`] long, ending in `…` when shortened.
    pub(super) title: String,
    pub(super) review: ExternalReview,
    pub(super) reasons: Vec<ExternalReviewReason>,
    /// `None` when no device may review it.
    pub(super) json: Option<String>,
    pub(super) sha256: String,
}

/// Copy what `delta` says about a tool call into `call`. ACP omits a field or
/// sends null when it did not change.
pub(super) fn merge(call: &mut Value, delta: &Value) {
    for key in ["title", "kind", "status"] {
        if delta[key].is_string() {
            call[key] = delta[key].clone();
        }
    }
    for key in ["rawInput", "locations", "content"] {
        if !delta[key].is_null() {
            call[key] = delta[key].clone();
        }
    }
}

fn plain(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), ToOwned::to_owned)
}

/// The entries of an ACP list. A value that is not a list is one odd entry.
fn entries(value: &Value) -> &[Value] {
    match value {
        Value::Null => &[],
        Value::Array(items) => items,
        other => std::slice::from_ref(other),
    }
}

fn location(item: &Value) -> Option<String> {
    let path = item["path"].as_str()?;
    match &item["line"] {
        Value::Null => Some(path.to_string()),
        line => line.as_u64().map(|line| format!("{path}:{line}")),
    }
}

/// The fields of a text or diff entry, or `None` for anything else.
fn known_content(item: &Value) -> Option<Vec<(&'static str, String)>> {
    match item["type"].as_str()? {
        "content" if item["content"]["type"] == "text" => {
            Some(vec![("content", item["content"]["text"].as_str()?.to_string())])
        }
        "diff" => {
            let old = &item["oldText"];
            if !old.is_null() && !old.is_string() {
                return None;
            }
            Some(vec![
                ("diff.path", item["path"].as_str()?.to_string()),
                ("diff.old", plain(old)),
                ("diff.new", item["newText"].as_str()?.to_string()),
            ])
        }
        _ => None,
    }
}

fn shorten(title: &str) -> String {
    if title.len() <= MAX_TITLE_BYTES {
        return title.to_string();
    }
    let mut end = MAX_TITLE_BYTES - '…'.len_utf8();
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &title[..end])
}

pub(super) fn describe(call: &Value) -> Operation {
    let id = call["toolCallId"].as_str().unwrap_or_default();
    let kind = call["kind"].as_str().unwrap_or_default();
    let title = call["title"]
        .as_str()
        .or((!kind.is_empty()).then_some(kind))
        .unwrap_or("Permission requested");

    let mut fields = Vec::new();
    let mut push = |name: &str, value: String| fields.push(Field { name: name.to_string(), value });
    match &call["rawInput"] {
        Value::Null => {}
        Value::Object(input) => {
            let mut input: Vec<_> = input.iter().collect();
            input.sort_unstable_by(|(a, _), (b, _)| a.as_bytes().cmp(b.as_bytes()));
            for (key, value) in input {
                push(&format!("input.{key}"), plain(value));
            }
        }
        input => push("input", plain(input)),
    }
    let mut unknown = false;
    for item in entries(&call["locations"]) {
        push("location", location(item).unwrap_or_else(|| {
            unknown = true;
            item.to_string()
        }));
    }
    for item in entries(&call["content"]) {
        match known_content(item) {
            Some(known) => known.into_iter().for_each(|(name, value)| push(name, value)),
            None => {
                unknown = true;
                push("content.other", item.to_string());
            }
        }
    }

    let json = serde_json::to_string(&Description { tool_call_id: id, kind, title, fields: &fields })
        .expect("strings always serialize");
    let too_long = json.len() > MAX_PHONE_BYTES
        || fields.len() > MAX_PHONE_FIELDS
        || id.len() > MAX_PHONE_ID_BYTES
        || kind.len() > MAX_PHONE_KIND_BYTES
        || title.len() > MAX_TITLE_BYTES;
    let reasons: Vec<_> = [
        (id.is_empty(), ExternalReviewReason::MissingToolCall),
        (fields.is_empty(), ExternalReviewReason::MissingDetails),
        (unknown, ExternalReviewReason::UnknownContent),
        (too_long, ExternalReviewReason::TooLong),
    ]
    .into_iter()
    .filter_map(|(applies, reason)| applies.then_some(reason))
    .collect();
    let review = if json.len() > MAX_COMPUTER_BYTES {
        ExternalReview::None
    } else if reasons.is_empty() {
        ExternalReview::Phone
    } else {
        ExternalReview::Computer
    };
    Operation {
        title: shorten(title),
        review,
        reasons,
        sha256: external_operation_sha256(&json),
        json: (review != ExternalReview::None).then_some(json),
    }
}
