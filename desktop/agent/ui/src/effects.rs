use std::time::Duration;
use std::process::Stdio;

use cosmic::app::Task;
use futures::future::{AbortRegistration, Abortable};
use tokio::io::AsyncWriteExt;

use crate::Message;
use crate::activities::{
    Action as ActivityAction, Request as ActivityRequest, Response as ActivityResponse,
};
use crate::bridge::SessionUpdateRequest;
use crate::bridge::{
    BridgeEndpoint, ChatRequest, cancel_task, ensure_bridge_endpoint, fetch_history, fetch_models,
    fetch_sessions, fork_session, queue_follow_up, search_sessions, session_exists, update_session,
};

pub(crate) fn connect_bridge() -> Task<Message> {
    Task::perform(
        async {
            ensure_bridge_endpoint()
                .await
                .map_err(|error| format!("{error:#}"))
        },
        |result| cosmic::Action::App(Message::BridgeConnected(result)),
    )
}

/// Speaks reply sentences as they arrive: the next sentence is synthesized
/// while the current one plays, like Pipecat's TTS → output transport queue.
pub(crate) fn speak_voice_reply(
    mut sentences: tokio::sync::mpsc::UnboundedReceiver<String>,
    generation: u64,
    spoken: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    mut held: tokio::sync::watch::Receiver<bool>,
    abort_registration: AbortRegistration,
) -> Task<Message> {
    Task::perform(
        Abortable::new(
            async move {
                let dir = std::env::temp_dir().join(format!("yuos-voice-reply-{}", std::process::id()));
                let _ = tokio::fs::remove_dir_all(&dir).await;
                tokio::fs::create_dir_all(&dir).await.map_err(|error| error.to_string())?;
                let (audio_sender, mut audio) = tokio::sync::mpsc::unbounded_channel();
                let synthesize = async move {
                    let mut index = 0;
                    while let Some(sentence) = sentences.recv().await {
                        let path = dir.join(format!("{generation}-{index}.wav"));
                        index += 1;
                        synthesize_speech(&sentence, &path).await?;
                        if audio_sender.send((sentence, path)).is_err() {
                            break;
                        }
                    }
                    Ok::<(), String>(())
                };
                let play = async move {
                    while let Some((sentence, path)) = audio.recv().await {
                        // A sentence the user talked over starts again once they are done.
                        let status = loop {
                            drop(held.wait_for(|held| !held).await);
                            let mut playback = tokio::process::Command::new("/usr/bin/pw-play");
                            playback.arg(&path).stdin(Stdio::null()).kill_on_drop(true);
                            let finished = tokio::select! {
                                status = playback.status() => Some(status),
                                Ok(_) = held.wait_for(|held| *held) => None,
                            };
                            if let Some(status) = finished {
                                break status.map_err(|error| error.to_string())?;
                            }
                        };
                        let _ = tokio::fs::remove_file(&path).await;
                        if !status.success() {
                            return Err(format!("pw-play exited with {status}"));
                        }
                        spoken.lock().unwrap_or_else(|e| e.into_inner()).push(sentence);
                    }
                    Ok(())
                };
                futures::try_join!(synthesize, play).map(|_| ())
            },
            abort_registration,
        ),
        move |result| {
            cosmic::Action::App(Message::VoiceReplyFinished {
                generation,
                result: result.unwrap_or_else(|_| Err("speech cancelled".into())),
            })
        },
    )
}

/// Opens the App that a sentence starts with, before the sentence is over.
pub(crate) fn open_heard_app(speech: String) -> Task<Message> {
    Task::perform(
        async move { open_app("--heard", &speech).await },
        |name| cosmic::Action::App(Message::LiveVoiceOpened(name)),
    )
}

/// Opens the App at once when the whole sentence asks for nothing else.
pub(crate) fn open_asked_app(prompt: String) -> Task<Message> {
    Task::perform(
        async move {
            let app = open_app("--asked", &prompt).await;
            (prompt, app)
        },
        |(prompt, app)| cosmic::Action::App(Message::LiveVoiceAsked { prompt, app }),
    )
}

/// The name of the App that `yu` opened for these words, if any.
async fn open_app(how: &str, words: &str) -> Option<String> {
    let output = tokio::process::Command::new("/usr/local/bin/yu")
        .args(["open", how, words])
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    let opened: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    opened["name"].as_str().map(str::to_owned)
}

pub(crate) fn say_to_task(endpoint: BridgeEndpoint, task_id: String, text: String) -> Task<Message> {
    Task::perform(
        async move {
            let accepted = crate::bridge::say_to_task(endpoint, &task_id, &text)
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!("could not hand speech to the task: {error:#}");
                    false
                });
            (text, accepted)
        },
        |(text, accepted)| cosmic::Action::App(Message::LiveVoiceSaid { text, accepted }),
    )
}

async fn synthesize_speech(text: &str, path: &std::path::Path) -> Result<(), String> {
    let mut child = tokio::process::Command::new("/usr/local/bin/yu")
        .args(["model", "speak", "--stdin", "--format", "wav", "--out"])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| error.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).await.map_err(|error| error.to_string())?;
    }
    let status = child.wait().await.map_err(|error| error.to_string())?;
    if !status.success() {
        return Err(format!("yu model speak exited with {status}"));
    }
    Ok(())
}

pub(crate) fn workspace_list_task(endpoint: BridgeEndpoint) -> Task<Message> {
    Task::perform(
        async move {
            crate::bridge::workspaces::list(endpoint)
                .await
                .map_err(|error| format!("{error:#}"))
        },
        |result| {
            cosmic::Action::App(Message::Workspaces(crate::workspaces::Message::Listed(result)))
        },
    )
}

/// Asks the Notes App for its titles; without them the notes are still listed.
async fn note_titles() -> crate::workspaces::NoteTitles {
    let output = tokio::process::Command::new("/usr/local/bin/yu")
        .args(["app", crate::workspaces::NOTES_APP, "list"])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(5), output).await else {
        return Default::default();
    };
    let library: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    library["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|note| Some((note["id"].as_str()?.to_owned(), note["title"].as_str()?.to_owned())))
        .collect()
}

pub(crate) fn workspace_task(
    endpoint: BridgeEndpoint,
    request: crate::workspaces::Request,
) -> Task<Message> {
    use crate::bridge::{memory_request, workspaces};
    use crate::workspaces::{Action, NOTES_APP, NoteTitles, Response, learned_note};
    use yuos_agent_protocol::{MemoryReadRequest, MemoryReference};

    let generation = request.generation;
    Task::perform(
        async move {
            let result = match request.action {
                Action::Get(id) => {
                    let reference = MemoryReference::Note {
                        name: learned_note(&id),
                    };
                    // The note exists only once the Agent has learned something here.
                    let learned =
                        memory_request(endpoint.clone(), "read", MemoryReadRequest { reference })
                            .await
                            .ok();
                    match workspaces::get(endpoint, &id).await {
                        Ok(view) => {
                            let titles = if view.objects.iter().any(|member| member.object.app_id == NOTES_APP) {
                                note_titles().await
                            } else {
                                NoteTitles::new()
                            };
                            Ok(Response::Opened(view, learned, titles))
                        }
                        Err(error) => Err(error),
                    }
                }
                Action::Control(action) => {
                    workspaces::control(endpoint, action).await.map(Response::View)
                }
                Action::Learned(update) => {
                    memory_request(endpoint, "update", update).await.map(Response::Learned)
                }
            };
            result.map(Box::new).map_err(|error| format!("{error:#}"))
        },
        move |result| {
            cosmic::Action::App(Message::Workspaces(crate::workspaces::Message::Fetched(
                generation, result,
            )))
        },
    )
}

pub(crate) fn fetch_models_task(endpoint: BridgeEndpoint) -> Task<Message> {
    Task::perform(
        async move {
            fetch_models(endpoint)
                .await
                .map_err(|error| format!("{error:#}"))
        },
        |result| cosmic::Action::App(Message::ModelsFetched(result)),
    )
}

pub(crate) fn external_agents_task(endpoint: BridgeEndpoint) -> Task<Message> {
    Task::perform(
        async move {
            crate::external::list_agents(endpoint)
                .await
                .map_err(|error| format!("{error:#}"))
        },
        |result| cosmic::Action::App(Message::ExternalAgentsFetched(result)),
    )
}

pub(crate) fn external_sessions_task(endpoint: BridgeEndpoint) -> Task<Message> {
    Task::perform(
        async move {
            crate::external::list_sessions(endpoint)
                .await
                .map_err(|error| format!("{error:#}"))
        },
        |result| cosmic::Action::App(Message::ExternalSessionsFetched(result, None)),
    )
}

pub(crate) fn fetch_sessions_task(endpoint: BridgeEndpoint, archived: bool) -> Task<Message> {
    Task::perform(
        async move {
            fetch_sessions(endpoint, archived)
                .await
                .map_err(|error| format!("{error:#}"))
        },
        |result| cosmic::Action::App(Message::SessionsFetched(result)),
    )
}

/// Waits out typing before searching; the caller drops stale queries.
pub(crate) fn session_search_due_task(query: String) -> Task<Message> {
    Task::perform(
        async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            query
        },
        |query| cosmic::Action::App(Message::SessionSearchDue(query)),
    )
}

pub(crate) fn search_sessions_task(endpoint: BridgeEndpoint, query: String) -> Task<Message> {
    Task::perform(
        async move {
            let result = search_sessions(endpoint, query.clone())
                .await
                .map_err(|error| format!("{error:#}"));
            (query, result)
        },
        |(query, result)| cosmic::Action::App(Message::SessionSearchFetched { query, result }),
    )
}

pub(crate) fn update_session_task(
    endpoint: BridgeEndpoint,
    session_id: String,
    request: SessionUpdateRequest,
) -> Task<Message> {
    Task::perform(
        async move {
            update_session(endpoint, &session_id, request)
                .await
                .map_err(|error| format!("{error:#}"))
        },
        |result| cosmic::Action::App(Message::SessionUpdated(result)),
    )
}

pub(crate) fn fork_session_task(
    endpoint: BridgeEndpoint,
    session_id: String,
    drop_user_turns: u32,
) -> Task<Message> {
    Task::perform(
        async move {
            fork_session(endpoint, &session_id, drop_user_turns)
                .await
                .map_err(|error| format!("{error:#}"))
        },
        |result| cosmic::Action::App(Message::SessionForked(result)),
    )
}

pub(crate) fn revert_session_task(
    endpoint: BridgeEndpoint,
    session_id: String,
    user_turns: u32,
    prompt: String,
) -> Task<Message> {
    Task::perform(
        async move {
            crate::bridge::revert_session(endpoint, &session_id, user_turns)
                .await
                .map_err(|error| format!("{error:#}"))
        },
        move |result| cosmic::Action::App(Message::SessionReverted { prompt, result }),
    )
}

pub(crate) fn activity_task(endpoint: BridgeEndpoint, request: ActivityRequest) -> Task<Message> {
    let generation = request.generation;
    Task::perform(
        async move {
            use crate::bridge;
            let result = match request.action {
                ActivityAction::List(state) => bridge::fetch_activities(endpoint, state)
                    .await
                    .map(ActivityResponse::List),
                ActivityAction::Get(id) => bridge::fetch_activity(endpoint, &id)
                    .await
                    .map(|detail| ActivityResponse::Detail(Box::new(detail))),
                ActivityAction::Receipts(id) => bridge::fetch_activity_receipts(endpoint, &id)
                    .await
                    .map(ActivityResponse::Receipts),
                ActivityAction::ExportContinuity(id) => {
                    bridge::export_activity_continuity(endpoint, &id)
                        .await
                        .map(|document| ActivityResponse::ContinuityDocument(Box::new(document)))
                }
                ActivityAction::ImportContinuity { request, .. } => {
                    bridge::import_activity_continuity(endpoint, request)
                        .await
                        .map(|acknowledgement| {
                            ActivityResponse::ContinuityImported(Box::new(acknowledgement))
                        })
                }
                ActivityAction::GetCapabilityPolicy(id) => {
                    bridge::fetch_activity_capability_policy(endpoint, &id)
                        .await
                        .map(ActivityResponse::CapabilityPolicy)
                }
                ActivityAction::SetCapabilityPolicy {
                    activity_id,
                    request,
                    ..
                } => bridge::set_activity_capability_policy(endpoint, &activity_id, request)
                    .await
                    .map(|policy| ActivityResponse::CapabilityPolicySaved(Box::new(policy))),
                ActivityAction::EnableCapabilityPolicy {
                    activity_id,
                    request,
                    ..
                } => bridge::enable_activity_capability_policy(endpoint, &activity_id, request)
                    .await
                    .map(|policy| ActivityResponse::CapabilityPolicySaved(Box::new(policy))),
                ActivityAction::GetExecutionLimits(id) => {
                    bridge::fetch_activity_execution_limits(endpoint, &id)
                        .await
                        .map(ActivityResponse::ExecutionLimits)
                }
                ActivityAction::SetExecutionLimits {
                    activity_id,
                    request,
                    ..
                } => bridge::set_activity_execution_limits(endpoint, &activity_id, request)
                    .await
                    .map(|limits| ActivityResponse::ExecutionLimitsSaved(Box::new(limits))),
                ActivityAction::EnableExecutionLimits {
                    activity_id,
                    request,
                    ..
                } => bridge::enable_activity_execution_limits(endpoint, &activity_id, request)
                    .await
                    .map(|limits| ActivityResponse::ExecutionLimitsSaved(Box::new(limits))),
                ActivityAction::GetMonetaryBudget(id) => {
                    bridge::fetch_activity_monetary_budget(endpoint, &id)
                        .await
                        .map(ActivityResponse::MonetaryBudget)
                }
                ActivityAction::SetMonetaryBudget {
                    activity_id,
                    request,
                    ..
                } => bridge::set_activity_monetary_budget(endpoint, &activity_id, request)
                    .await
                    .map(|budget| ActivityResponse::MonetaryBudgetSaved(Box::new(budget))),
                ActivityAction::EnableMonetaryBudget {
                    activity_id,
                    request,
                    ..
                } => bridge::enable_activity_monetary_budget(endpoint, &activity_id, request)
                    .await
                    .map(|budget| ActivityResponse::MonetaryBudgetSaved(Box::new(budget))),
                ActivityAction::GetSchedulingPriority(id) => {
                    bridge::fetch_activity_scheduling_priority(endpoint, &id)
                        .await
                        .map(ActivityResponse::SchedulingPriority)
                }
                ActivityAction::GetAutomaticWork(id) =>
                    bridge::fetch_activity_auto_work(endpoint,&id).await
                        .map(|response|ActivityResponse::AutomaticWork(Box::new(response))),
                ActivityAction::SetAutomaticWork {activity_id,request} =>
                    bridge::set_activity_auto_work(endpoint,&activity_id,request).await
                        .map(|work|ActivityResponse::AutomaticWorkSaved(Box::new(work))),
                ActivityAction::EnableAutomaticWork {activity_id,request} =>
                    bridge::enable_activity_auto_work(endpoint,&activity_id,request).await
                        .map(|work|ActivityResponse::AutomaticWorkSaved(Box::new(work))),
                ActivityAction::SetSchedulingPriority {
                    activity_id,
                    request,
                    ..
                } => bridge::set_activity_scheduling_priority(endpoint, &activity_id, request)
                    .await
                    .map(|policy| ActivityResponse::SchedulingPrioritySaved(Box::new(policy))),
                ActivityAction::ObjectStateList { activity_id, query } => {
                    bridge::fetch_activity_object_state(endpoint, &activity_id, query)
                        .await
                        .map(ActivityResponse::ObjectState)
                }
                ActivityAction::RecordObjectState {
                    activity_id,
                    request,
                } => bridge::record_activity_object_state(endpoint, &activity_id, request)
                    .await
                    .map(|entry| ActivityResponse::ObjectStateRecorded(Box::new(entry))),
                ActivityAction::Objects(id) => bridge::fetch_activity_objects(endpoint, &id)
                    .await
                    .map(ActivityResponse::Objects),
                ActivityAction::OperationPreview {
                    activity_id,
                    request,
                    ..
                } => bridge::preview_activity_operation(endpoint, &activity_id, request)
                    .await
                    .map(|preview| ActivityResponse::OperationPreview(Box::new(preview))),
                ActivityAction::AttachObject(id, body) => {
                    bridge::attach_activity_object(endpoint, &id, body)
                        .await
                        .map(|activity| ActivityResponse::Saved(Box::new(activity)))
                }
                ActivityAction::Create(body) => bridge::create_activity(endpoint, body)
                    .await
                    .map(|activity| ActivityResponse::Saved(Box::new(activity))),
                ActivityAction::Update(id, body) => bridge::update_activity(endpoint, &id, body)
                    .await
                    .map(|activity| ActivityResponse::Saved(Box::new(activity))),
                ActivityAction::Transition(id, body) => {
                    bridge::transition_activity(endpoint, &id, body)
                        .await
                        .map(|activity| ActivityResponse::Saved(Box::new(activity)))
                }
                ActivityAction::Run(id, body) => bridge::run_activity(endpoint, &id, body)
                    .await
                    .map(ActivityResponse::Work),
                ActivityAction::CancelJob(id) => bridge::cancel_activity_job(endpoint, &id)
                    .await
                    .map(ActivityResponse::JobCancellation),
                ActivityAction::RetryJob(id) => bridge::retry_activity_job(endpoint, &id)
                    .await
                    .map(ActivityResponse::Work),
            };
            result.map_err(|error| format!("{error:#}"))
        },
        move |result| {
            cosmic::Action::App(Message::Activities(crate::activities::Message::Loaded {
                generation,
                result,
            }))
        },
    )
}

pub(crate) fn fetch_history_task(endpoint: BridgeEndpoint, session_id: String) -> Task<Message> {
    Task::perform(
        async move {
            let result = fetch_history(endpoint, &session_id)
                .await
                .map_err(|error| format!("{error:#}"));
            (session_id, result)
        },
        |(session_id, result)| cosmic::Action::App(Message::HistoryFetched { session_id, result }),
    )
}

pub(crate) fn confirm_provisional_task(
    endpoint: BridgeEndpoint,
    session_index: usize,
    session_id: String,
) -> Task<Message> {
    Task::perform(
        async move {
            for attempt in 0..5 {
                match session_exists(endpoint.clone(), &session_id).await {
                    Ok(true) => return (session_id, Ok(true)),
                    Ok(false) if attempt < 4 => {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    Ok(false) => return (session_id, Ok(false)),
                    Err(error) => return (session_id, Err(format!("{error:#}"))),
                }
            }
            (session_id, Ok(false))
        },
        move |(session_id, result)| {
            cosmic::Action::App(Message::ProvisionalResolved {
                session_index,
                session_id,
                result,
            })
        },
    )
}

pub(crate) fn open_stream(
    endpoint: BridgeEndpoint,
    request: ChatRequest,
    generation: u64,
    abort_registration: AbortRegistration,
) -> Task<Message> {
    cosmic::Task::stream(cosmic::iced::stream::channel(
        32,
        move |mut sender: cosmic::iced::futures::channel::mpsc::Sender<Message>| async move {
            use futures::SinkExt;
            use futures_util::StreamExt;
            let stream_future = async move {
                match crate::sse::open_chat_stream(endpoint, request).await {
                    Ok(stream) => {
                        let mut stream = std::pin::pin!(stream);
                        while let Some(item) = stream.next().await {
                            let message = match item {
                                Ok(event) => Message::Stream(generation, event),
                                Err(error) => {
                                    Message::TransportError(generation, format!("{error:#}"))
                                }
                            };
                            let terminal = matches!(
                                message,
                                Message::Stream(_, crate::bridge::StreamEvent::Error(_))
                                    | Message::TransportError(_, _)
                            );
                            if sender.send(message).await.is_err() || terminal {
                                return;
                            }
                        }
                        let _ = sender.send(Message::StreamEnded(generation)).await;
                    }
                    Err(error) => {
                        let _ = sender
                            .send(Message::TransportError(generation, format!("{error:#}")))
                            .await;
                    }
                }
            };
            let _ = Abortable::new(stream_future, abort_registration).await;
        },
    ))
    .map(cosmic::Action::App)
}

pub(crate) fn open_task_stream(
    endpoint: BridgeEndpoint,
    task_id: String,
    generation: u64,
    abort_registration: AbortRegistration,
) -> Task<Message> {
    cosmic::Task::stream(cosmic::iced::stream::channel(
        32,
        move |mut sender: cosmic::iced::futures::channel::mpsc::Sender<Message>| async move {
            use futures::SinkExt;
            use futures_util::StreamExt;
            let stream_future = async move {
                match crate::sse::open_task_stream(endpoint, &task_id).await {
                    Ok(stream) => {
                        let mut stream = std::pin::pin!(stream);
                        while let Some(item) = stream.next().await {
                            let message = match item {
                                Ok(event) => Message::Stream(generation, event),
                                Err(error) => {
                                    Message::TransportError(generation, format!("{error:#}"))
                                }
                            };
                            let terminal = matches!(
                                message,
                                Message::Stream(_, crate::bridge::StreamEvent::Error(_))
                                    | Message::TransportError(_, _)
                            );
                            if sender.send(message).await.is_err() || terminal {
                                return;
                            }
                        }
                        let _ = sender.send(Message::StreamEnded(generation)).await;
                    }
                    Err(error) => {
                        let _ = sender
                            .send(Message::TransportError(generation, format!("{error:#}")))
                            .await;
                    }
                }
            };
            let _ = Abortable::new(stream_future, abort_registration).await;
        },
    ))
    .map(cosmic::Action::App)
}

pub(crate) fn rebuild_queue_task(
    endpoint: BridgeEndpoint,
    running: String,
    queued: Vec<String>,
    requests: Vec<ChatRequest>,
    stop: bool,
) -> Task<Message> {
    Task::perform(
        async move {
            for id in queued.iter().rev() {
                crate::bridge::cancel_followup(endpoint.clone(), id)
                    .await
                    .map_err(|error| format!("{error:#}"))?;
            }
            let mut tail = running;
            let mut ids = Vec::new();
            for request in requests {
                tail = queue_follow_up(endpoint.clone(), &tail, request)
                    .await
                    .map_err(|error| format!("{error:#}"))?
                    .task_id;
                ids.push(tail.clone());
            }
            Ok(ids)
        },
        move |result| cosmic::Action::App(Message::QueueRebuilt { result, stop }),
    )
}

pub(crate) fn queue_follow_up_task(
    endpoint: BridgeEndpoint,
    predecessor_id: String,
    request: ChatRequest,
    prompt: String,
) -> Task<Message> {
    Task::perform(
        async move {
            let result = queue_follow_up(endpoint, &predecessor_id, request)
                .await
                .map_err(|error| format!("{error:#}"));
            (prompt, result)
        },
        |(prompt, result)| cosmic::Action::App(Message::FollowUpQueued { prompt, result }),
    )
}

pub(crate) fn cancel_stream(
    endpoint: BridgeEndpoint,
    task_id: String,
    generation: u64,
) -> Task<Message> {
    Task::perform(
        async move {
            cancel_task(endpoint, &task_id)
                .await
                .map_err(|error| format!("{error:#}"))
        },
        move |result| {
            cosmic::Action::App(Message::CancelFinished { generation, result })
        },
    )
}
