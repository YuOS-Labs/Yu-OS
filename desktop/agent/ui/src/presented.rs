//! Tool calls whose input is the presentation: `yu_clarify` question cards
//! and `yu_todo` task lists, replayed from the transcript.

use yuos_agent_protocol::{ToolCallView, ToolResultView};

use crate::session::{ChatMessage, ChatRole};

pub(crate) const CLARIFY: &str = "yu_clarify";
pub(crate) const TODO: &str = "yu_todo";

pub(crate) fn is_presented(call: &ToolCallView) -> bool {
    question(call).is_some() || (call.name == TODO && call.input.is_object())
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Question {
    pub(crate) question: String,
    pub(crate) options: Vec<String>,
    pub(crate) reason: Option<String>,
}

pub(crate) fn question(call: &ToolCallView) -> Option<Question> {
    if call.name != CLARIFY {
        return None;
    }
    let input = call.input.as_object()?;
    let question = input.get("question")?.as_str()?.trim();
    if question.is_empty() {
        return None;
    }
    let options = input
        .get("options")
        .and_then(|options| options.as_array())
        .map(|options| {
            options
                .iter()
                .filter_map(|option| option.as_str())
                .map(str::trim)
                .filter(|option| !option.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let reason = input
        .get("reason")
        .and_then(|reason| reason.as_str())
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(String::from);
    Some(Question {
        question: question.to_string(),
        options,
        reason,
    })
}

/// A sent prompt, as opposed to a tool-result row or a streaming placeholder.
pub(crate) fn is_prompt(message: &ChatMessage) -> bool {
    message.role() == ChatRole::User
        && (!message.content.trim().is_empty() || !message.attachments.is_empty())
}

/// The newest question asked since the last prompt, which the next prompt answers.
pub(crate) fn pending_question(messages: &[ChatMessage]) -> Option<Question> {
    let start = messages.iter().rposition(is_prompt).map_or(0, |index| index + 1);
    messages[start..]
        .iter()
        .flat_map(|message| message.tool_calls.iter())
        .filter_map(question)
        .last()
}

/// The prompt that answered the question asked in `messages[index]`.
pub(crate) fn answer_after(messages: &[ChatMessage], index: usize) -> Option<&ChatMessage> {
    messages.get(index + 1..)?.iter().find(|message| is_prompt(message))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

impl TaskStatus {
    fn parse(value: Option<&serde_json::Value>) -> Self {
        match value.and_then(|value| value.as_str()) {
            Some("in_progress") => Self::InProgress,
            Some("completed") => Self::Completed,
            Some("cancelled") => Self::Cancelled,
            _ => Self::Pending,
        }
    }

    pub(crate) fn done(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Task {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) status: TaskStatus,
}

pub(crate) type TaskList = Vec<Task>;

pub(crate) fn completed(list: &TaskList) -> usize {
    list.iter().filter(|task| task.status.done()).count()
}

pub(crate) fn finished(list: &TaskList) -> bool {
    list.iter().all(|task| task.status.done())
}

/// Apply one `yu_todo` call the way the tool applies it to its session file.
fn apply(list: &mut Option<TaskList>, call: &ToolCallView) {
    let Some(input) = call.input.as_object() else {
        return;
    };
    match input.get("command").and_then(|command| command.as_str()) {
        Some("write") => {
            let tasks = input
                .get("items")
                .and_then(|items| items.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let title = item.get("title")?.as_str()?.trim();
                            (!title.is_empty()).then(|| Task {
                                id: item
                                    .get("id")
                                    .and_then(|id| id.as_str())
                                    .unwrap_or_default()
                                    .to_string(),
                                title: title.to_string(),
                                status: TaskStatus::parse(item.get("status")),
                            })
                        })
                        .collect::<TaskList>()
                })
                .unwrap_or_default();
            *list = (!tasks.is_empty()).then_some(tasks);
        }
        Some("set_status") => {
            let id = input.get("id").and_then(|id| id.as_str());
            if let (Some(list), Some(id)) = (list.as_mut(), id)
                && let Some(task) = list.iter_mut().find(|task| task.id == id)
            {
                task.status = TaskStatus::parse(input.get("status"));
            }
        }
        Some("clear") => *list = None,
        _ => {}
    }
}

fn failed(call: &ToolCallView, results: &[ToolResultView]) -> bool {
    !call.id.is_empty()
        && results
            .iter()
            .any(|result| result.id == call.id && result.is_error)
}

/// Replay every successful `yu_todo` call in `message` onto `list`.
/// Returns whether the message carried one.
pub(crate) fn replay(list: &mut Option<TaskList>, message: &ChatMessage) -> bool {
    let mut touched = false;
    for call in message.tool_calls.iter().filter(|call| call.name == TODO) {
        if !failed(call, &message.tool_results) {
            apply(list, call);
            touched = true;
        }
    }
    touched
}

/// The list docked above the composer: the newest one, until it is finished
/// and a later prompt has moved on.
pub(crate) fn docked(messages: &[ChatMessage]) -> Option<TaskList> {
    let mut list = None;
    let mut moved_on = false;
    for message in messages {
        if replay(&mut list, message) {
            moved_on = false;
        } else if is_prompt(message) {
            moved_on = true;
        }
    }
    list.filter(|list| !(moved_on && finished(list)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskChange {
    Added(String),
    Removed(String),
    Started(String),
    Completed(String),
    Cancelled(String),
    Reset(String),
}

/// What one message changed, matching tasks by id.
pub(crate) fn changes(before: Option<&TaskList>, after: Option<&TaskList>) -> Vec<TaskChange> {
    let empty = TaskList::new();
    let before = before.unwrap_or(&empty);
    let after = after.unwrap_or(&empty);
    let mut out = Vec::new();
    for task in after {
        match before.iter().find(|old| old.id == task.id) {
            None => out.push(TaskChange::Added(task.title.clone())),
            Some(old) if old.status != task.status => out.push(match task.status {
                TaskStatus::InProgress => TaskChange::Started(task.title.clone()),
                TaskStatus::Completed => TaskChange::Completed(task.title.clone()),
                TaskStatus::Cancelled => TaskChange::Cancelled(task.title.clone()),
                TaskStatus::Pending => TaskChange::Reset(task.title.clone()),
            }),
            Some(_) => {}
        }
    }
    for task in before {
        if !after.iter().any(|new| new.id == task.id) {
            out.push(TaskChange::Removed(task.title.clone()));
        }
    }
    out
}
