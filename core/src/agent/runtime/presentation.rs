//! User-visible streaming projection.
//!
//! Provider events and tool progress carry complete inputs and outputs
//! because the runtime needs them for tool execution, memory, and audit.
//! User-facing sinks receive this projection instead: tool identity without
//! arguments and lifecycle status without successful result bodies.
//! Failed result previews are redacted and bounded so users can understand
//! why a tool failed without exposing secrets or dumping arbitrary output.

use std::sync::Arc;

use serde_json::Value;

use crate::agent::llm::accumulate::{SinkReady, StreamSink};
use crate::agent::llm::{ContentBlock, StreamEvent};
use crate::agent::tools::progressive;

use super::progress::{ProgressReady, ProgressSink};

pub fn user_visible_stream_sink(inner: Arc<dyn StreamSink>) -> Arc<dyn StreamSink> {
    Arc::new(UserVisibleStreamSink { inner })
}

pub fn user_visible_progress_sink(inner: Arc<dyn ProgressSink>) -> Arc<dyn ProgressSink> {
    Arc::new(UserVisibleProgressSink { inner })
}

struct UserVisibleStreamSink {
    inner: Arc<dyn StreamSink>,
}

impl StreamSink for UserVisibleStreamSink {
    fn wait_ready(&self) -> Option<SinkReady<'_>> {
        self.inner.wait_ready()
    }

    fn on_event(&self, event: &StreamEvent) {
        match event {

            StreamEvent::ToolUseStart { name, .. } if name == progressive::TOOL_CALL => {}
            StreamEvent::ToolInputDelta { .. } => {}
            StreamEvent::ToolUse(call) => {
                let mut visible = call.clone();
                if let Some((name, _)) =
                    progressive::resolve_visible_identity(&visible.name, &visible.input)
                {
                    visible.name = name;
                }
                visible.input = Value::Null;
                self.inner.on_event(&StreamEvent::ToolUse(visible));
            }
            StreamEvent::Message(response) => {
                let mut visible = response.clone();
                for block in &mut visible.content {
                    if let ContentBlock::ToolUse { name, input, .. } = block {
                        if let Some((resolved_name, _)) =
                            progressive::resolve_visible_identity(name, input)
                        {
                            *name = resolved_name;
                        }
                        *input = Value::Null;
                    }
                }
                for call in &mut visible.tool_calls {
                    if let Some((name, _)) =
                        progressive::resolve_visible_identity(&call.name, &call.input)
                    {
                        call.name = name;
                    }
                    call.input = Value::Null;
                }
                self.inner.on_event(&StreamEvent::Message(visible));
            }

            _ => self.inner.on_event(event),
        }
    }
}

struct UserVisibleProgressSink {
    inner: Arc<dyn ProgressSink>,
}

impl ProgressSink for UserVisibleProgressSink {
    fn on_memory_access(&self, id: &str, name: &str, sources: &[crate::agent::memory::access::MemoryAccess]) {
        self.inner.on_memory_access(id, name, sources);
    }
    fn wait_ready(&self) -> Option<ProgressReady<'_>> {
        self.inner.wait_ready()
    }

    fn on_tool_start(&self, id: &str, name: &str, _input: &Value) {
        self.inner.on_tool_start(id, name, &Value::Null);
    }

    fn on_tool_result(
        &self,
        id: &str,
        name: &str,
        ok: bool,
        latency_ms: u64,
        bytes_returned: usize,
        content_preview: &str,
    ) {
        let visible_preview = if ok {
            String::new()
        } else {
            let redacted =
                crate::agent::safety::redact::Redactor::default_set().redact(content_preview);
            super::progress::preview_with_limit(&redacted, super::progress::DEFAULT_PREVIEW_BYTES)
        };
        self.inner
            .on_tool_result(id, name, ok, latency_ms, bytes_returned, &visible_preview);
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/runtime/presentation.rs"
    ));
}
