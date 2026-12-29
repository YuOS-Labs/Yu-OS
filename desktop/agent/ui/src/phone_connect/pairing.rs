use std::process::Stdio;
use std::time::Duration;

use cosmic::app::Task;
use futures::{SinkExt, channel::mpsc::Sender};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, oneshot};
use tokio::time::Instant;

use super::{Action, AppMessage, Event, Message, Secret, YU, start_failed};
use crate::fl;

// A quick leave/reopen must not let an old command issue a replacement
// after its successor has started.
static PAIRING: Mutex<()> = Mutex::const_new(());

pub(super) fn task(
    action: Action,
    generation: u64,
    cancel: oneshot::Receiver<()>,
) -> Task<AppMessage> {
    cosmic::Task::stream(cosmic::iced::stream::channel(
        4,
        move |mut sender: Sender<Event>| async move {
            let result = run(action, cancel, &mut sender).await;
            let _ = sender.send(Event::Finished(result)).await;
        },
    ))
    .map(move |event| cosmic::Action::App(AppMessage::Phone(Message::Pairing(generation, event))))
}

struct PairingChild(Child);

impl PairingChild {
    fn terminate(&self) {
        // Tokio's kill_on_drop sends SIGKILL. The CLI needs SIGTERM to
        // invalidate its own pending secret under the pairing lock.
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        if let Some(pid) = self.0.id().and_then(|id| i32::try_from(id).ok()) {
            let signal = tokio::signal::unix::SignalKind::terminate();
            // SAFETY: this is our unreaped child. Its PID cannot be reused
            // until wait completes, at which point Child::id returns None.
            unsafe { kill(pid, signal.as_raw_value()) };
        }
    }
}

impl Drop for PairingChild {
    fn drop(&mut self) {
        // Also cover the UI runtime dropping the stream on window close.
        self.terminate();
    }
}

async fn run(
    action: Action,
    mut cancel: oneshot::Receiver<()>,
    sender: &mut Sender<Event>,
) -> Result<String, String> {
    let _exclusive = PAIRING.lock().await;
    if !matches!(cancel.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
        return Err(fl!("phone-cancelled"));
    }
    let args: &[&str] = match action {
        Action::Pair => &["pair", "--json-events"],
        Action::AuthorizePhone => &["authorize-phone", "--json-events"],
        Action::Lan => &["pair", "--lan", "--json-events"],
        Action::Code => &["pair", "--code", "--json-events"],
    };
    let mut child = PairingChild(
        Command::new(YU)
            .arg("cloud")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| start_failed(args[0], &error))?,
    );
    let stdout = child
        .0
        .stdout
        .take()
        .ok_or_else(|| fl!("phone-output-failed"))?;
    let mut lines = BufReader::new(stdout).lines();
    let mut output_done = false;
    let mut stop_at = None;
    let mut progress = Progress::default();
    loop {
        tokio::select! {
            biased;
            _ = &mut cancel, if stop_at.is_none() => {
                child.terminate();
                stop_at = Some(Instant::now() + Duration::from_secs(3));
            }
            _ = tokio::time::sleep_until(stop_at.unwrap_or_else(Instant::now)), if stop_at.is_some() => {
                // Only force a stuck command after giving it time to clean up.
                let _ = child.0.kill().await;
                return Err(fl!("phone-pair-failed"));
            }
            line = lines.next_line(), if !output_done => {
                let Some(line) = line.map_err(|_| fl!("phone-output-failed"))? else {
                    output_done = true;
                    continue;
                };
                if let Some(event) = progress.read(action, &line)? {
                    sender.send(event).await.map_err(|_| fl!("phone-cancelled"))?;
                }
            }
            status = child.0.wait(), if output_done => {
                let status = status.map_err(|_| fl!("phone-wait-failed"))?;
                return match progress.result {
                    Some(Ok(name)) if status.success() => Ok(name),
                    Some(Err(error)) => Err(error),
                    _ if stop_at.is_some() => Err(fl!("phone-cancelled")),
                    _ => Err(pair_failed(action)),
                };
            }
        }
    }
}

fn pair_failed(action: Action) -> String {
    match action {
        Action::Lan => fl!("phone-lan-failed"),
        Action::Code => fl!("phone-code-failed"),
        Action::Pair | Action::AuthorizePhone => fl!("phone-pair-failed"),
    }
}

fn handshake_expired(action: Action) -> String {
    if action == Action::Code {
        fl!("phone-code-handshake-expired")
    } else {
        fl!("phone-claim-expired")
    }
}

#[derive(Default)]
struct Progress {
    offered: bool,
    claimed: bool,
    result: Option<Result<String, String>>,
}

impl Progress {
    // Only project known fields. In particular, never forward raw stdout,
    // stderr or JSON parse diagnostics to the UI or its debug messages.
    fn read(&mut self, action: Action, line: &str) -> Result<Option<Event>, String> {
        if line.trim().is_empty() || matches!(self.result, Some(Err(_))) {
            return Ok(None);
        }
        let invalid = || fl!("phone-pair-failed");
        let value: Value = serde_json::from_str(line).map_err(|_| invalid())?;
        if self.result.is_some() {
            return Err(invalid());
        }
        match value["event"].as_str() {
            Some("pairing_qr") if !self.offered => {
                let uri = value["uri"].as_str().ok_or_else(invalid)?;
                let valid = match action {
                    Action::Lan => uri.starts_with("yuos://lan?") && uri.len() <= 512,
                    Action::Pair | Action::AuthorizePhone => uri.starts_with("yuos://bind?"),
                    Action::Code => false,
                };
                if !valid {
                    return Err(invalid());
                }
                self.offered = true;
                Ok(Some(Event::Qr(Secret(uri.to_owned()))))
            }
            Some("pairing_code") if action == Action::Code && !self.offered => {
                let code = value["code"].as_str().ok_or_else(invalid)?;
                if code.len() != 12
                    || !code
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || matches!(b, b'2'..=b'7'))
                {
                    return Err(invalid());
                }
                let expires_at = value["expires_at"]
                    .as_i64()
                    .filter(|seconds| *seconds > 0)
                    .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
                    .ok_or_else(invalid)?;
                self.offered = true;
                Ok(Some(Event::Code {
                    code: Secret(code.to_owned()),
                    expires_at,
                }))
            }
            Some("pairing_claimed") if self.offered && !self.claimed => {
                self.claimed = true;
                Ok(Some(Event::Claimed))
            }
            Some("pairing_ended") => {
                self.result = Some(Err(match value["reason"].as_str() {
                    Some("expired") if action == Action::Code => fl!("phone-code-expired"),
                    Some("expired") => fl!("phone-qr-expired"),
                    Some("handshake_expired") => handshake_expired(action),
                    Some("cancelled") => fl!("phone-cancelled"),
                    Some("replaced") if action == Action::Code => fl!("phone-code-replaced"),
                    Some("replaced") => fl!("phone-qr-replaced"),
                    _ => invalid(),
                }));
                Ok(None)
            }
            None if value.get("error").is_some() => {
                // Cloud pairing reports the same error before and after a claim.
                // The LAN message includes an OS diagnostic after the prefix.
                const CLOUD_EXPIRED: &str = "pairing expired; run the command again";
                const LAN_PORT_UNAVAILABLE: &str = "TCP port 47913 is not available for phones:";
                self.result = Some(Err(match (action, value["error"].as_str()) {
                    (Action::Pair | Action::AuthorizePhone, Some(CLOUD_EXPIRED)) => {
                        if self.claimed {
                            handshake_expired(action)
                        } else {
                            fl!("phone-qr-expired")
                        }
                    }
                    (Action::Lan, Some(error)) if error.starts_with(LAN_PORT_UNAVAILABLE) => {
                        fl!("phone-lan-port-unavailable")
                    }
                    _ => pair_failed(action),
                }));
                Ok(None)
            }
            None if self.offered && value["status"] == "authorized" => {
                let name = value["name"].as_str().ok_or_else(invalid)?;
                self.result = Some(Ok(name.to_owned()));
                Ok(None)
            }
            None if value["status"] == "claimed" => {
                self.result = Some(Err(handshake_expired(action)));
                Ok(None)
            }
            _ => Err(invalid()),
        }
    }
}
