//! The exact description of the operation behind a permission request, and
//! which devices can show all of it.

use serde::Serialize;
use serde_json::{Map, Value};
use yuos_agent_protocol::{ExternalEvent, ExternalReview, ExternalReviewReason, external_operation_sha256};

const MAX_COMPUTER_BYTES: usize = 1024 * 1024;
const MAX_PHONE_BYTES: usize = 32 * 1024;
const MAX_PHONE_FIELDS: usize = 256;
const MAX_PHONE_ID_BYTES: usize = 256;
const MAX_PHONE_KIND_BYTES: usize = 64;
const MAX_TITLE_BYTES: usize = 1024;
/// What a transcript event may show of an operation that is too long.
const MAX_PREVIEW_BYTES: usize = 16 * 1024;
const MAX_PREVIEW_ITEMS: usize = 64;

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

impl Operation {
    pub(super) fn too_long(&self) -> bool {
        self.reasons.contains(&ExternalReviewReason::TooLong)
    }
}

/// The fields that `delta` gives a value. ACP omits a field or sends null when
/// it did not change.
fn given(delta: &Value) -> impl Iterator<Item = &'static str> {
    let texts = ["title", "kind", "status"].into_iter().filter(|key| delta[*key].is_string());
    let values = ["rawInput", "locations", "content"].into_iter().filter(|key| !delta[*key].is_null());
    texts.chain(values)
}

/// Copy what `delta` says about a tool call into `call`.
pub(super) fn merge(call: &mut Value, delta: &Value) {
    for key in given(delta) {
        call[key] = delta[key].clone();
    }
}

/// Drop from `call` the fields that the newer `delta` replaces.
pub(super) fn supersede(call: &mut Value, delta: &Value) {
    if let Some(call) = call.as_object_mut() {
        for key in given(delta) {
            call.remove(key);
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

/// `text` in at most `max` bytes, ending in `…` when shortened.
fn shorten(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max - '…'.len_utf8();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// Long strings and lists cut short and marked with `…`.
fn preview(value: &Value) -> Value {
    match value {
        Value::String(text) => shorten(text, MAX_TITLE_BYTES).into(),
        Value::Array(items) => {
            let mut short: Vec<_> = items.iter().take(MAX_PREVIEW_ITEMS).map(preview).collect();
            if items.len() > MAX_PREVIEW_ITEMS {
                short.push("…".into());
            }
            short.into()
        }
        Value::Object(entries) => {
            let mut short: Map<_, _> =
                entries.iter().take(MAX_PREVIEW_ITEMS).map(|(key, value)| (key.clone(), preview(value))).collect();
            if entries.len() > MAX_PREVIEW_ITEMS {
                short.insert("…".into(), "…".into());
            }
            short.into()
        }
        other => other.clone(),
    }
}

/// Cut a transcript event of a too long operation down to a preview. Only the
/// desktop's review route returns such an operation whole. An output that is not
/// part of the operation (`output_described` is false) stays as it is.
pub(super) fn abridge(event: &mut ExternalEvent, output_described: bool) {
    match event {
        ExternalEvent::ToolCall { title, kind, status, input, .. } => {
            *title = shorten(title, MAX_TITLE_BYTES);
            *kind = shorten(kind, MAX_PHONE_KIND_BYTES);
            *status = shorten(status, MAX_PHONE_KIND_BYTES);
            *input = preview(input);
            if input.to_string().len() > MAX_PREVIEW_BYTES {
                *input = Value::Null;
            }
        }
        ExternalEvent::ToolCallUpdate { title, status, output, .. } => {
            let cut = |text: &mut Option<String>, max| *text = text.take().map(|text| shorten(&text, max));
            cut(title, MAX_TITLE_BYTES);
            cut(status, MAX_PHONE_KIND_BYTES);
            if output_described {
                cut(output, MAX_PREVIEW_BYTES);
            }
        }
        _ => {}
    }
}

/// The ID that events give a tool call: a digest stands in for one that is too
/// long to show, so every event of the call still agrees.
pub(super) fn event_id(id: &str) -> String {
    if id.len() > MAX_PHONE_ID_BYTES { external_operation_sha256(id) } else { id.to_string() }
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
        title: shorten(title, MAX_TITLE_BYTES),
        review,
        reasons,
        sha256: external_operation_sha256(&json),
        json: (review != ExternalReview::None).then_some(json),
    }
}
