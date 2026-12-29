mod pairing;

use std::{fmt, process::Stdio};

use cosmic::app::Task;
use serde::Deserialize;
use tokio::sync::oneshot;

use crate::{Message as AppMessage, fl};

const YU: &str = "/usr/local/bin/yu";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Pair,
    AuthorizePhone,
    Lan,
    Code,
}

#[derive(Debug, Clone)]
pub enum Message {
    Start(Action),
    Cancel,
    RemoveApproval(String),
    Refreshed(u64, Result<Snapshot, String>),
    Pairing(u64, Event),
}

// The framework can format messages and state for debugging.
#[derive(Clone)]
pub struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl Secret {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Default)]
pub enum State {
    #[default]
    Checking,
    Unbound,
    Bound {
        name: String,
        phone_count: usize,
        service: String,
    },
    Starting,
    WaitingForScan {
        action: Action,
        uri: Secret,
    },
    WaitingForCode {
        code: Secret,
        expires_at: chrono::DateTime<chrono::Utc>,
    },
    WaitingForPhone(Action),
    Cancelling,
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum Event {
    Qr(Secret),
    Code {
        code: Secret,
        expires_at: chrono::DateTime<chrono::Utc>,
    },
    Claimed,
    Finished(Result<String, String>),
}

pub(crate) enum Notice {
    Connected(String),
    Failed { action: Action, error: String },
}

struct Attempt {
    action: Action,
    cancel: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
pub(crate) struct PhoneConnect {
    pub state: State,
    pub notice: Option<Notice>,
    pub approvals: Vec<Approval>,
    generation: u64,
    attempt: Option<Attempt>,
}

/// A phone allowed to approve requests on this computer.
#[derive(Debug, Clone, Deserialize)]
pub struct Approval {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub state: State,
    pub approvals: Vec<Approval>,
}

#[derive(Deserialize)]
struct Status {
    bound: bool,
    #[serde(default)]
    approvals: Vec<Approval>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    phones: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    service: String,
}

impl PhoneConnect {
    pub(crate) fn active(&self) -> bool {
        self.attempt.is_some()
    }

    pub(crate) fn leave(&mut self) {
        // Dropping the sender also requests termination if the window closes.
        self.attempt = None;
        self.generation = self.generation.wrapping_add(1);
        self.state = State::Checking;
        self.notice = None;
        self.approvals.clear();
    }

    pub(crate) fn refresh(&mut self, remove: Option<String>) -> Task<AppMessage> {
        if self.active() {
            return Task::none();
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.state = State::Checking;
        let fetch = async move {
            if let Some(id) = remove {
                yu_cloud(&["remove-approval", &id]).await?;
            }
            read_status().await
        };
        Task::perform(fetch, move |result| {
            cosmic::Action::App(AppMessage::Phone(Message::Refreshed(generation, result)))
        })
    }

    pub(crate) fn update(&mut self, message: Message) -> Task<AppMessage> {
        match message {
            Message::Start(action) if !self.active() => {
                self.generation = self.generation.wrapping_add(1);
                let (cancel, receiver) = oneshot::channel();
                self.attempt = Some(Attempt {
                    action,
                    cancel: Some(cancel),
                });
                self.notice = None;
                self.state = State::Starting;
                return pairing::task(action, self.generation, receiver);
            }
            Message::Cancel => {
                if let Some(cancel) = self.attempt.as_mut().and_then(|a| a.cancel.take()) {
                    self.state = State::Cancelling;
                    let _ = cancel.send(());
                }
            }
            Message::RemoveApproval(id) => return self.refresh(Some(id)),
            Message::Refreshed(generation, result) if generation == self.generation => {
                match result {
                    Ok(snapshot) => {
                        self.state = snapshot.state;
                        self.approvals = snapshot.approvals;
                    }
                    Err(error) => self.state = State::Failed(error),
                }
            }
            Message::Pairing(generation, event) if generation == self.generation => {
                let Some(attempt) = &self.attempt else {
                    return Task::none();
                };
                let action = attempt.action;
                match event {
                    Event::Finished(result) => {
                        self.attempt = None;
                        self.notice = Some(match result {
                            Ok(name) => Notice::Connected(name),
                            Err(error) => Notice::Failed { action, error },
                        });
                        // Direct authorization says nothing about the cloud binding.
                        return self.refresh(None);
                    }
                    _ if attempt.cancel.is_none() => {}
                    Event::Qr(uri) => self.state = State::WaitingForScan { action, uri },
                    Event::Code { code, expires_at } => {
                        self.state = State::WaitingForCode { code, expires_at };
                    }
                    // The redemption deadline no longer applies. Only the CLI
                    // knows whether the subsequent handshake has completed.
                    Event::Claimed => self.state = State::WaitingForPhone(action),
                }
            }
            _ => {}
        }
        Task::none()
    }
}

fn start_failed(command: &str, error: &std::io::Error) -> String {
    fl!("phone-start-failed", command = command, error = error.to_string())
}

fn exited(command: &str, status: std::process::ExitStatus) -> String {
    fl!("phone-exited", command = command, status = status.to_string())
}

async fn yu_cloud(args: &[&str]) -> Result<Vec<u8>, String> {
    let command = args[0];
    let output = tokio::process::Command::new(YU)
        .arg("cloud")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await
        .map_err(|error| start_failed(command, &error))?;
    if !output.status.success() {
        return Err(exited(command, output.status));
    }
    Ok(output.stdout)
}

async fn read_status() -> Result<Snapshot, String> {
    let status: Status = serde_json::from_slice(&yu_cloud(&["status"]).await?)
        .map_err(|_| fl!("phone-status-missing"))?;
    let state = if status.bound {
        State::Bound {
            name: status.name,
            phone_count: status.phones.len(),
            service: status.service,
        }
    } else {
        State::Unbound
    };
    Ok(Snapshot {
        state,
        approvals: status.approvals,
    })
}
