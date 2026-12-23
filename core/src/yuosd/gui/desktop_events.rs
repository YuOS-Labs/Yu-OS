//! One read-only event connection for each authenticated GUI instance, and for
//! the Shell that runs on the host.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

use yuos_display_control::ProcessIdentity;
use yuos_display_registry::registry::GuiControl;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::caps::{Cap, Scope, Verb};
use crate::yuosd::client_identity::ClientIdentity;
use crate::yuosd::protocol::{BrokerError, Response};
use crate::yuosd::transport::PeerStream;
use crate::yuosd::wire::{RequestId, MAX_REQUEST_BYTES};

use super::broker::respond;
use super::manager::{Job, Manager, Phase};

struct Subscription<'a>(&'a AtomicBool);

impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn authorize(job: &Job, process: &ProcessIdentity) -> Result<(), BrokerError> {
    let registration = &job.registration;
    let view = registration.snapshot(process).map_err(BrokerError::authorization)?;
    if job.stopping()
        || job.state.lock().map_err(|_| BrokerError::unavailable("GUI status lock poisoned"))?.phase != Phase::Running
        || view.expires_in.is_zero()
    {
        return Err(BrokerError::authorization("the desktop GUI is no longer live"));
    }
    if registration.desktop_shell {
        let observe = Cap::new(Verb::SYS_OBSERVE, Scope::name("desktop"));
        if !view.caps.covers(&observe) {
            return Err(BrokerError::authorization("desktop observation is not permitted"));
        }
    } else if registration.gui_entry.is_some() || job.desktop_ids.is_empty() {
        return Err(BrokerError::authorization("reopen events require an exported default GUI"));
    }
    Ok(())
}

async fn snapshot(control: &GuiControl, observe: bool) -> Result<Value, BrokerError> {
    let mut value = crate::yuosd::desktop::window_snapshot(control, observe)
        .await.map_err(BrokerError::execution)?;
    let running = Manager::get().and_then(|manager| {
        manager.running_desktop_ids(control.owner_uid, control.epoch)
    }).map_err(BrokerError::unavailable)?;
    value["running_apps"] = json!(running);
    Ok(value)
}

pub(super) async fn serve(
    mut stream: PeerStream,
    job: &Job,
    process: &ProcessIdentity,
    id: RequestId,
    mut shutdown: watch::Receiver<bool>,
) {
    if let Err(error) = authorize(job, process) {
        respond(&mut stream, Response::handler_error(id, error)).await;
        return;
    }
    if job.desktop_feed.swap(true, Ordering::AcqRel) {
        respond(&mut stream, Response::handler_error(id, BrokerError::authorization(
            "this GUI already has a desktop event connection",
        ))).await;
        return;
    }
    let _subscription = Subscription(&job.desktop_feed);
    let shell = job.registration.desktop_shell;
    let mut changes = if shell {
        job.registration.control.desktop_updates()
    } else {
        job.reopen.subscribe()
    };
    let mut previous = None;
    loop {
        let payload = if shell {
            tokio::select! {
                _ = shutdown.changed() => return,
                payload = snapshot(&job.registration.control, previous.is_none()) => payload,
            }
        } else {
            Ok(json!({"event": if previous.is_none() { "ready" } else { "reopen" }}))
        };
        let payload = match payload.and_then(|payload| {
            authorize(job, process)?;
            Ok(payload)
        }) {
            Ok(payload) => payload,
            Err(error) => {
                respond(&mut stream, Response::handler_error(id, error)).await;
                return;
            }
        };
        if !shell || previous.as_ref() != Some(&payload) {
            let response = Response::ok(id.clone(), payload.clone());
            if !tokio::select! {
                _ = shutdown.changed() => false,
                succeeded = respond(&mut stream, response) => succeeded,
            } {
                return;
            }
            previous = Some(payload);
        }
        tokio::select! {
            _ = shutdown.changed() => return,
            _ = stream.read_request(MAX_REQUEST_BYTES) => return,
            result = changes.changed() => {
                if result.is_err() { return; }
            }
        }
    }
}

fn host_control(client: &ClientIdentity) -> Result<GuiControl, BrokerError> {
    if !crate::yuosd::authority::is_official_caller(client) {
        return Err(BrokerError::authorization("desktop events require the system Shell"));
    }
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let pid = client.pid
        .ok_or_else(|| BrokerError::authorization("desktop event peer pid is unavailable"))?;
    crate::yuosd::desktop::window_target(owner, pid).map_err(BrokerError::unavailable)
}

/// Apps on the host are not all managed GUI instances, so an open window
/// counts as a running App.
async fn host_snapshot(control: &GuiControl, observe: bool) -> Result<Value, BrokerError> {
    let mut value = snapshot(control, observe).await?;
    let managed = value["running_apps"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let windows = value["windows"].as_array().into_iter().flatten()
        .filter_map(|window| window["app_id"].as_str());
    let running = json!(managed
        .chain(windows)
        .filter(|id| !id.is_empty())
        .collect::<BTreeSet<_>>());
    value["running_apps"] = running;
    Ok(value)
}

/// Feeds the host Shell over its ordinary broker connection. Returns the
/// closing response, which is what the request's audit record describes.
pub(in crate::yuosd) async fn serve_host(
    stream: &mut PeerStream,
    id: &RequestId,
    client: &ClientIdentity,
) -> Response {
    let control = match host_control(client) {
        Ok(control) => control,
        Err(error) => return Response::handler_error(id.clone(), error),
    };
    let mut changes = control.desktop_updates();
    let mut previous = None;
    loop {
        let payload = match host_snapshot(&control, previous.is_none()).await {
            Ok(payload) => payload,
            Err(error) => return Response::handler_error(id.clone(), error),
        };
        if previous.as_ref() != Some(&payload) {
            if !respond(stream, Response::ok(id.clone(), payload.clone())).await {
                break;
            }
            previous = Some(payload);
        }
        tokio::select! {
            _ = stream.wait_for_input() => break,
            result = changes.changed() => {
                if result.is_err() { break; }
            }
        }
    }
    Response::ok(id.clone(), json!({"event": "closed"}))
}
