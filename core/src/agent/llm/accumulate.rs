//! Drain a [`crate::agent::llm::Provider::chat_stream`] response into a
//! complete [`crate::agent::llm::ChatResponse`] while forwarding each
//! event to a [`StreamSink`] for live UI / logging.
//!
//! This is the bridge between the streaming provider surface (live
//! token / tool-input deltas) and the existing single-response runtime
//! loop. Callers that want live token feeds plug a [`StreamSink`] in
//! through [`super::providers::common::accumulate_stream`] (this
//! function); callers that don't care about live events can keep
//! using `provider.chat()` directly.
//!
//! Behaviour:
//! - Text deltas concatenate into one `Text` content block.
//! - `ToolUseStart` opens a new `ToolUse` block; `ToolInputDelta`
//!   accumulates partial JSON into that block; the final `ToolUse`
//!   event seals the input as parsed JSON.
//! - A `Message` event is adopted verbatim, but the stream must still
//!   provide a following `Done` event.
//! - `Done` records `finish` + `usage` and terminates accumulation.
//! - The first `Err(LlmError::...)` from the stream propagates and
//!   aborts. Sinks still receive any successful events that arrived
//!   before the error.
//! - EOF before `Done` is an upstream-malformed error; partial text and
//!   tool calls are never returned as a successful response.
//! - `Warning` events are forwarded to the sink but do not appear in
//!   the assembled `ChatResponse`.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures_util::stream::BoxStream;
use futures_util::StreamExt;

use super::types::{ChatResponse, ContentBlock, FinishReason, StreamEvent, ToolCall, Usage};
use super::{LlmError, Result};

pub type SinkReady<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>>;

/// A consumer that wants to be notified of each [`StreamEvent`] as it
/// flows past. Implementations must be `Send + Sync` because the
/// stream is awaited inside a tokio task; they should also be cheap
/// (the sink is invoked synchronously between event dequeue and
/// accumulator update — slow sinks back-pressure the stream).
pub trait StreamSink: Send + Sync {
    /// Return a future that resolves once the sink can accept another
    /// event. Bounded transports override this to apply backpressure
    /// without blocking a tokio worker thread.
    fn wait_ready(&self) -> Option<SinkReady<'_>> {
        None
    }

    fn on_event(&self, event: &StreamEvent);
}

/// Convenience: a `StreamSink` impl that does nothing. Useful as a
/// default when callers want streaming semantics without a UI.
pub struct NullSink;

impl StreamSink for NullSink {
    fn on_event(&self, _event: &StreamEvent) {}
}

const THOUGHT_DELIMITERS: [(&str, &str); 3] = [
    ("[::thought", "]::"),
    ("<thought>", "</thought>"),
    ("<think>", "</think>"),
];

fn trailing_prefix_len(text: &str, delimiters: &[&str]) -> usize {
    let mut keep = 0;
    for &delim in delimiters {
        let max_len = (delim.len() - 1).min(text.len());
        for len in (1..=max_len).rev() {
            if len > keep && text.ends_with(&delim[..len]) {
                keep = len;
                break;
            }
        }
    }
    keep
}

/// Strips inline model thought fences (`[::thought ... ]::`, `<thought>...</thought>`,
/// `<think>...</think>`) across arbitrary streaming chunk boundaries, routing any
/// non-empty thought text to `StreamEvent::Reasoning` and dropping empty blocks.
struct ThoughtTagFilter {
    pending: String,
    in_thought: Option<&'static str>,
    thought_buf: String,
    emitted_visible: bool,
    strip_leading_newlines: bool,
}

impl ThoughtTagFilter {
    fn new() -> Self {
        Self {
            pending: String::new(),
            in_thought: None,
            thought_buf: String::new(),
            emitted_visible: false,
            strip_leading_newlines: false,
        }
    }

    fn emit_visible(&mut self, slice: &str, out: &mut Vec<StreamEvent>) {
        let text = if self.strip_leading_newlines {
            slice.trim_start_matches(['\r', '\n'])
        } else {
            slice
        };
        if !text.is_empty() {
            self.emitted_visible = true;
            self.strip_leading_newlines = false;
            out.push(StreamEvent::TextDelta {
                text: text.to_string(),
            });
        }
    }

    fn emit_thought(&mut self, out: &mut Vec<StreamEvent>) {
        let trimmed = self.thought_buf.trim();
        if !trimmed.is_empty() {
            out.push(StreamEvent::Reasoning {
                id: String::new(),
                summary: vec![trimmed.to_string()],
                encrypted_content: None,
            });
        }
        self.thought_buf.clear();
    }

    fn push(&mut self, chunk: &str) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        if chunk.is_empty() {
            return out;
        }
        self.pending.push_str(chunk);

        loop {
            if let Some(close) = self.in_thought {
                if let Some(pos) = self.pending.find(close) {
                    self.thought_buf.push_str(&self.pending[..pos]);
                    self.emit_thought(&mut out);
                    self.pending.drain(..pos + close.len());
                    self.in_thought = None;
                    if !self.emitted_visible {
                        self.strip_leading_newlines = true;
                    }
                } else {
                    let keep = trailing_prefix_len(&self.pending, &[close]);
                    let take = self.pending.len() - keep;
                    if take > 0 {
                        self.thought_buf.push_str(&self.pending[..take]);
                        self.pending.drain(..take);
                    }
                    break;
                }
            } else {
                let earliest = THOUGHT_DELIMITERS
                    .iter()
                    .filter_map(|&(open, close)| {
                        self.pending.find(open).map(|pos| (pos, open.len(), close))
                    })
                    .min_by_key(|&(pos, _, _)| pos);
                if let Some((pos, open_len, close)) = earliest {
                    if pos > 0 {
                        let visible = self.pending[..pos].to_string();
                        self.emit_visible(&visible, &mut out);
                    }
                    self.pending.drain(..pos + open_len);
                    self.in_thought = Some(close);
                } else {
                    let opens = [
                        THOUGHT_DELIMITERS[0].0,
                        THOUGHT_DELIMITERS[1].0,
                        THOUGHT_DELIMITERS[2].0,
                    ];
                    let keep = trailing_prefix_len(&self.pending, &opens);
                    let take = self.pending.len() - keep;
                    if take > 0 {
                        let visible = self.pending[..take].to_string();
                        self.emit_visible(&visible, &mut out);
                        self.pending.drain(..take);
                    }
                    break;
                }
            }
        }
        out
    }

    fn flush_non_thought(&mut self) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        if self.in_thought.is_none() && !self.pending.is_empty() {
            let tail = std::mem::take(&mut self.pending);
            self.emit_visible(&tail, &mut out);
        }
        out
    }

    fn flush(&mut self) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        if self.in_thought.take().is_some() {
            if !self.pending.is_empty() {
                self.thought_buf.push_str(&self.pending);
                self.pending.clear();
            }
            self.emit_thought(&mut out);
        } else if !self.pending.is_empty() {
            let tail = std::mem::take(&mut self.pending);
            self.emit_visible(&tail, &mut out);
        }
        out
    }
}

pub(crate) fn strip_inline_thoughts_text(text: &str) -> String {
    if !THOUGHT_DELIMITERS.iter().any(|&(open, _)| text.contains(open)) {
        return text.to_string();
    }
    let mut filter = ThoughtTagFilter::new();
    let mut events = filter.push(text);
    events.extend(filter.flush());
    let mut visible = String::with_capacity(text.len());
    for event in events {
        if let StreamEvent::TextDelta { text } = event {
            visible.push_str(&text);
        }
    }
    visible
}

pub(crate) fn clean_response_thoughts(resp: &mut ChatResponse) {
    let has_marker = resp.content.iter().any(|block| {
        matches!(block, ContentBlock::Text { text }
            if THOUGHT_DELIMITERS.iter().any(|&(open, _)| text.contains(open)))
    });
    if !has_marker {
        return;
    }
    let mut cleaned = Vec::with_capacity(resp.content.len());
    for block in std::mem::take(&mut resp.content) {
        match block {
            ContentBlock::Text { text } => {
                let mut filter = ThoughtTagFilter::new();
                let mut events = filter.push(&text);
                events.extend(filter.flush());
                let mut visible = String::new();
                for event in events {
                    match event {
                        StreamEvent::TextDelta { text } => visible.push_str(&text),
                        StreamEvent::Reasoning {
                            id,
                            summary,
                            encrypted_content,
                        } => cleaned.push(ContentBlock::Reasoning {
                            id,
                            summary,
                            encrypted_content,
                        }),
                        _ => {}
                    }
                }
                if !visible.is_empty() {
                    cleaned.push(ContentBlock::Text { text: visible });
                }
            }
            other => cleaned.push(other),
        }
    }
    resp.content = cleaned;
}

async fn dispatch_event(
    event: StreamEvent,
    sink: &Arc<dyn StreamSink>,
    accumulator: &mut Accumulator,
) -> Result<bool> {
    if let Some(ready) = sink.wait_ready() {
        if !ready.await {
            return Err(LlmError::Stream("stream sink closed".into()));
        }
    }
    sink.on_event(&event);
    Ok(accumulator.feed(event))
}

/// Drain the entire stream, forwarding each event to `sink`, and
/// return a fully-assembled [`ChatResponse`].
///
/// `model` is used as the response's `model` field if no explicit
/// `Message` event is received.
pub async fn accumulate_stream(
    mut stream: BoxStream<'_, Result<StreamEvent>>,
    sink: Arc<dyn StreamSink>,
    model: &str,
) -> Result<ChatResponse> {
    let mut accumulator = Accumulator::new(model);
    let mut thought_filter = ThoughtTagFilter::new();

    while let Some(item) = stream.next().await {
        match item? {
            StreamEvent::TextDelta { text } => {
                for ev in thought_filter.push(&text) {
                    if dispatch_event(ev, &sink, &mut accumulator).await? {
                        return Ok(accumulator.finish());
                    }
                }
            }
            StreamEvent::Message(mut resp) => {
                for ev in thought_filter.flush() {
                    let _ = dispatch_event(ev, &sink, &mut accumulator).await?;
                }
                clean_response_thoughts(&mut resp);
                if dispatch_event(StreamEvent::Message(resp), &sink, &mut accumulator).await? {
                    return Ok(accumulator.finish());
                }
            }
            event @ (StreamEvent::ToolUseStart { .. } | StreamEvent::ToolUse(_)) => {
                for ev in thought_filter.flush_non_thought() {
                    let _ = dispatch_event(ev, &sink, &mut accumulator).await?;
                }
                if dispatch_event(event, &sink, &mut accumulator).await? {
                    return Ok(accumulator.finish());
                }
            }
            event @ StreamEvent::Done { .. } => {
                for ev in thought_filter.flush() {
                    let _ = dispatch_event(ev, &sink, &mut accumulator).await?;
                }
                if dispatch_event(event, &sink, &mut accumulator).await? {
                    return Ok(accumulator.finish());
                }
            }
            event => {
                if dispatch_event(event, &sink, &mut accumulator).await? {
                    return Ok(accumulator.finish());
                }
            }
        }
    }

    Err(LlmError::UpstreamMalformed(
        "stream ended before terminal Done event".into(),
    ))
}

/// State machine for assembling streamed events into a single
/// `ChatResponse`. Public to the crate so callers can build their own
/// driver loops without going through `accumulate_stream`.
pub(crate) struct Accumulator {
    model: String,
    /// Accumulated text — flushed into one `Text` block at finish().
    text: String,
    /// Tool blocks indexed by `tool_use.id` so out-of-order
    /// ToolInputDelta events still target the right block. BTreeMap
    /// preserves insertion order's deterministic-by-id but ToolUse
    /// blocks are emitted in the order ToolUseStart events arrived.
    tool_use_starts: Vec<(String, String)>, // (id, name) in arrival order
    tool_input_partials: BTreeMap<String, String>, // id → accumulated partial JSON
    /// Final ToolUse events override the partial JSON (provider-validated).
    finalised_tools: BTreeMap<String, serde_json::Value>,
    /// Provider-owned reasoning items that must survive into conversation
    /// history for a subsequent tool-result request.
    reasoning: Vec<ContentBlock>,
    tool_state: Vec<ContentBlock>,
    /// If a `Message` event arrives, we adopt the response verbatim
    /// and skip the assembled blocks/tools.
    explicit_message: Option<ChatResponse>,
    finish: FinishReason,
    usage: Usage,
    saw_done: bool,
}

impl Accumulator {
    pub(crate) fn new(model: &str) -> Self {
        Self {
            model: model.to_string(),
            text: String::new(),
            tool_use_starts: Vec::new(),
            tool_input_partials: BTreeMap::new(),
            finalised_tools: BTreeMap::new(),
            reasoning: Vec::new(),
            tool_state: Vec::new(),
            explicit_message: None,
            finish: FinishReason::Stop,
            usage: Usage::default(),
            saw_done: false,
        }
    }

    /// Feed one event. Returns true on the terminal `Done` event so
    /// callers can stop pulling.
    pub(crate) fn feed(&mut self, event: StreamEvent) -> bool {
        match event {
            StreamEvent::TextDelta { text } => {
                self.text.push_str(&text);
                false
            }
            StreamEvent::ToolUseStart { id, name } => {
                self.tool_use_starts.push((id.clone(), name));
                self.tool_input_partials.entry(id).or_default();
                false
            }
            StreamEvent::ToolInputDelta { id, partial_json } => {
                self.tool_input_partials
                    .entry(id)
                    .or_default()
                    .push_str(&partial_json);
                false
            }
            StreamEvent::ToolUse(tc) => {
                self.finalised_tools.insert(tc.id.clone(), tc.input.clone());
                // Auto-register the start in case the provider
                // skipped ToolUseStart (e.g. Bedrock when the JSON
                // arrives all at once).
                if !self.tool_use_starts.iter().any(|(id, _)| id == &tc.id) {
                    self.tool_use_starts.push((tc.id.clone(), tc.name.clone()));
                }
                false
            }
            StreamEvent::ToolState {
                tool_use_id,
                thought_signature,
            } => {
                self.tool_state.push(ContentBlock::ToolState {
                    tool_use_id,
                    thought_signature,
                });
                false
            }
            StreamEvent::Reasoning {
                id,
                summary,
                encrypted_content,
            } => {
                self.reasoning.push(ContentBlock::Reasoning {
                    id,
                    summary,
                    encrypted_content,
                });
                false
            }
            StreamEvent::Message(resp) => {
                self.explicit_message = Some(resp);
                false
            }
            StreamEvent::Done { finish, usage } => {
                self.finish = finish;
                self.usage = usage;
                self.saw_done = true;
                true
            }
            StreamEvent::Warning { .. } => {
                // Surfaced to the sink only — does not affect the
                // assembled response.
                false
            }
        }
    }

    pub(crate) fn finish(self) -> ChatResponse {
        if let Some(mut resp) = self.explicit_message {
            // If the stream produced an explicit Message event but
            // also Done with usage, prefer the Done usage (more
            // accurate per provider conventions for the streamed
            // path).
            if self.saw_done {
                resp.finish_reason = self.finish;
                resp.usage = self.usage;
            }
            return resp;
        }

        // Re-emit accumulated text first, then tool_use blocks in
        // the order their starts arrived.
        let mut content = self.reasoning;
        content.extend(self.tool_state);
        if !self.text.is_empty() {
            content.push(ContentBlock::Text { text: self.text });
        }
        let mut tool_calls: Vec<ToolCall> = Vec::new();
        for (id, name) in &self.tool_use_starts {
            // Prefer the finalised value; fall back to parsing the
            // accumulated partial JSON; on parse failure use Null
            // (Anthropic's convention for empty input).
            let input = if let Some(v) = self.finalised_tools.get(id) {
                v.clone()
            } else {
                self.tool_input_partials
                    .get(id)
                    .and_then(|s| {
                        if s.is_empty() {
                            Some(serde_json::Value::Object(Default::default()))
                        } else {
                            serde_json::from_str(s).ok()
                        }
                    })
                    .unwrap_or(serde_json::Value::Null)
            };
            content.push(ContentBlock::ToolUse {
                id: id.clone(),
                name: name.clone(),
                input: input.clone(),
            });
            tool_calls.push(ToolCall {
                id: id.clone(),
                name: name.clone(),
                input,
            });
        }

        // If the stream had tool_use blocks but the provider didn't
        // emit Done with ToolUse finish reason, upgrade unless refused/filtered.
        let finish = if !tool_calls.is_empty()
            && !matches!(self.finish, FinishReason::Refusal | FinishReason::ContentFilter)
        {
            FinishReason::ToolUse
        } else {
            self.finish
        };

        ChatResponse {
            model: self.model,
            content,
            tool_calls,
            finish_reason: finish,
            usage: self.usage,
        }
    }
}

/// Forwarder that swallows all events. Used as the default sink
/// when none is supplied.
pub fn null_sink() -> Arc<dyn StreamSink> {
    Arc::new(NullSink)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/llm/accumulate.rs"
    ));
}
