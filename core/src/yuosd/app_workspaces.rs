//! Official Apps' capability-gated access to the owner's Workspaces.
//!
//! This reuses the owner management implementation, so path, revision and
//! sharing checks have one definition. An App holds `workspace.observe` to
//! look and additionally `workspace.manage` to change; the model holds
//! neither. What an App may change is defined once in `workspaces::manage`.

use serde_json::Value;

use super::authority::Decision;
use super::client_identity::ClientIdentity;
use super::protocol::BrokerError;
use super::wire::requests::{AppWorkspaceControl, AppWorkspaceRequest};
use super::workspaces as owner_surface;
use crate::caps::{Cap, Verb};
use crate::workspaces::{self, WorkspaceAction};

/// What the request does, validated before any authority is spent.
enum Plan {
    List,
    Get(String),
    Change(WorkspaceAction),
}

/// Capabilities a request needs. Changing implies looking because the response
/// is the full Workspace view.
fn plan(request: AppWorkspaceRequest) -> Result<(Plan, Vec<Cap>), BrokerError> {
    request.validate().map_err(BrokerError::execution)?;
    if request.owner_only() {
        return Err(BrokerError::authorization(
            "this Workspace change is available only to the owner",
        ));
    }
    let observe = Cap::unscoped(Verb::WORKSPACE_OBSERVE);
    Ok(match request {
        AppWorkspaceRequest::List {} => (Plan::List, vec![observe]),
        AppWorkspaceRequest::Get { id } => (Plan::Get(id), vec![observe]),
        AppWorkspaceRequest::Change { change } => (
            Plan::Change(change),
            vec![observe, Cap::unscoped(Verb::WORKSPACE_MANAGE)],
        ),
    })
}

fn authorize(authority: &Decision, caps: &[Cap]) -> Result<(), BrokerError> {
    authority
        .require_all(caps)
        .map(|_| ())
        .map_err(BrokerError::authorization)
}

fn json<T: serde::Serialize>(value: T) -> Result<Value, BrokerError> {
    serde_json::to_value(value).map_err(|e| BrokerError::unavailable(e.to_string()))
}

pub async fn control(
    params: Value,
    client: &ClientIdentity,
    authority: &Decision,
) -> Result<Value, BrokerError> {
    let request: AppWorkspaceControl = serde_json::from_value(params)
        .map_err(|_| BrokerError::execution("invalid Workspace request"))?;
    let (plan, caps) = plan(request.request)?;
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    if authority.owner_uid() != owner {
        return Err(BrokerError::authorization("Workspace owner mismatch"));
    }
    authorize(authority, &caps)?;
    owner_surface::verified_owner(owner)?;
    match plan {
        Plan::List => json(owner_surface::list_for_owner(owner)?),
        Plan::Get(id) => json(owner_surface::get_for_owner(owner, &id)?),
        Plan::Change(change) => json(
            owner_surface::control_for_owner(
                owner,
                workspaces::ControlRequest { request: change },
                Some(client),
            )
            .await?,
        ),
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/app_workspaces.rs"
    ));
}
