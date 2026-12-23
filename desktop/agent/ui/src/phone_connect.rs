use std::process::Stdio;

use cosmic::app::Task;
use futures::future::{AbortRegistration, Abortable};
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::{Message, fl};

const YU: &str = "/usr/local/bin/yu";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Pair,
    AuthorizePhone,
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
    Starting(Action),
    WaitingForScan {
        action: Action,
        uri: String,
    },
    WaitingForPhone {
        action: Action,
        uri: String,
    },
    Connected {
        name: String,
    },
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum Event {
    Qr {
        action: Action,
        uri: String,
    },
    Claimed {
        action: Action,
    },
    Finished {
        action: Action,
        result: Result<Outcome, String>,
    },
}

impl Event {
    pub(crate) fn action(&self) -> Action {
        match self {
            Self::Qr { action, .. } | Self::Claimed { action } | Self::Finished { action, .. } => {
                *action
            }
        }
    }
}

impl State {
    pub(crate) fn action(&self) -> Option<Action> {
        match self {
            Self::Starting(action)
            | Self::WaitingForScan { action, .. }
            | Self::WaitingForPhone { action, .. } => Some(*action),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub name: String,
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
    phones: Vec<String>,
    #[serde(default)]
    service: String,
}

pub(crate) fn status_task() -> Task<Message> {
    Task::perform(read_status(), |result| {
        cosmic::Action::App(Message::PhoneStatusFetched(result))
    })
}

pub(crate) fn remove_approval_task(id: String) -> Task<Message> {
    let remove = async move {
        yu_cloud(&["remove-approval", &id]).await?;
        read_status().await
    };
    Task::perform(remove, |result| {
        cosmic::Action::App(Message::PhoneStatusFetched(result))
    })
}

pub(crate) fn pair_task(action: Action, registration: AbortRegistration) -> Task<Message> {
    cosmic::Task::stream(cosmic::iced::stream::channel(
        16,
        move |mut sender: cosmic::iced::futures::channel::mpsc::Sender<Message>| async move {
            use futures::SinkExt;

            let run = async {
                let subcommand = match action {
                    Action::Pair => "pair",
                    Action::AuthorizePhone => "authorize-phone",
                };
                let mut child = tokio::process::Command::new(YU)
                    .args(["cloud", subcommand, "--json-events"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|error| start_failed(subcommand, &error))?;

                let stdout = child.stdout.take().ok_or_else(|| fl!("phone-output-failed"))?;
                let stderr = child.stderr.take().ok_or_else(|| fl!("phone-output-failed"))?;
                let mut stdout_lines = BufReader::new(stdout).lines();
                let mut stderr_lines = BufReader::new(stderr).lines();
                let mut stdout_open = true;
                let mut stderr_open = true;
                let mut response_lines = Vec::new();
                let mut details = Vec::new();
                while stdout_open || stderr_open {
                    tokio::select! {
                        line = stdout_lines.next_line(), if stdout_open => {
                            let line = line.map_err(|error| format!("{}: {error}", fl!("phone-output-failed")))?;
                            if let Some(line) = line {
                                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) {
                                    match value["event"].as_str() {
                                        Some("pairing_qr") => {
                                            if let Some(uri) = value["uri"].as_str() {
                                                let _ = sender.send(Message::PhonePairing(Event::Qr {
                                                    action,
                                                    uri: uri.to_string(),
                                                })).await;
                                            }
                                            continue;
                                        }
                                        Some("pairing_claimed") => {
                                            let _ = sender.send(Message::PhonePairing(Event::Claimed { action })).await;
                                            continue;
                                        }
                                        _ => {}
                                    }
                                }
                                response_lines.push(line);
                            } else {
                                stdout_open = false;
                            }
                        }
                        line = stderr_lines.next_line(), if stderr_open => {
                            let line = line.map_err(|error| format!("{}: {error}", fl!("phone-output-failed")))?;
                            if let Some(line) = line {
                                if !line.trim().is_empty() {
                                    details.push(line);
                                }
                            } else {
                                stderr_open = false;
                            }
                        }
                    }
                }

                let status = child
                    .wait()
                    .await
                    .map_err(|error| format!("{}: {error}", fl!("phone-wait-failed")))?;
                let response_output = response_lines.join("\n");
                if !status.success() {
                    let output_error = serde_json::from_str::<serde_json::Value>(&response_output)
                        .ok()
                        .and_then(|value| value["error"].as_str().map(str::to_string));
                    let message = output_error
                        .or_else(|| details.last().cloned())
                        .or_else(|| {
                            (!response_output.trim().is_empty())
                                .then(|| response_output.trim().to_string())
                        });
                    return Err(message.unwrap_or_else(|| exited(subcommand, status)));
                }

                let response: serde_json::Value = serde_json::from_str(&response_output)
                    .map_err(|error| invalid_response(subcommand, &error))?;
                let status = response["status"]
                    .as_str()
                    .ok_or_else(|| fl!("phone-status-missing"))?;
                if status != "authorized" {
                    return Err(fl!("phone-claim-expired"));
                }
                Ok(Outcome {
                    name: response["name"].as_str().unwrap_or_default().to_string(),
                })
            };

            if let Ok(result) = Abortable::new(run, registration).await {
                let _ = sender
                    .send(Message::PhonePairing(Event::Finished { action, result }))
                    .await;
            }
        },
    ))
    .map(cosmic::Action::App)
}

fn start_failed(command: &str, error: &std::io::Error) -> String {
    fl!("phone-start-failed", command = command, error = error.to_string())
}

fn exited(command: &str, status: std::process::ExitStatus) -> String {
    fl!("phone-exited", command = command, status = status.to_string())
}

fn invalid_response(command: &str, error: &serde_json::Error) -> String {
    fl!("phone-invalid-response", command = command, error = error.to_string())
}

async fn yu_cloud(args: &[&str]) -> Result<Vec<u8>, String> {
    let command = args[0];
    let output = tokio::process::Command::new(YU)
        .arg("cloud")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|error| start_failed(command, &error))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(if detail.trim().is_empty() {
            exited(command, output.status)
        } else {
            detail.trim().to_string()
        });
    }
    Ok(output.stdout)
}

async fn read_status() -> Result<Snapshot, String> {
    let status: Status = serde_json::from_slice(&yu_cloud(&["status"]).await?)
        .map_err(|error| invalid_response("status", &error))?;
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
