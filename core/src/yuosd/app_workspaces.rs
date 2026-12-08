//! Official Apps' capability-gated access to the owner's Workspaces.
//!
//! This reuses the owner management implementation, so path, revision and
//! sharing checks have one definition. An App holds `workspace.observe` to
//! look and additionally `workspace.manage` to change; the model holds
//! neither. Deletion, notes, Activity membership and temporary cross-Workspace
//! reads stay on the owner surfaces.

use serde_json::Value;

use super::authority::Decision;
use super::client_identity::ClientIdentity;
use super::protocol::BrokerError;
use super::wire::requests::{AppWorkspaceControl, AppWorkspaceRequest};
use super::workspaces as owner_surface;
use crate::caps::{Cap, Verb};
use crate::workspaces::{self, WorkspaceAction};

/// Changes an App may make. Everything else is refused before authority is spent.
fn app_may(change: &WorkspaceAction) -> bool {
    matches!(
        change,
        WorkspaceAction::Create { .. }
            | WorkspaceAction::Update { .. }
            | WorkspaceAction::Archive { .. }
            | WorkspaceAction::Tag { .. }
            | WorkspaceAction::Untag { .. }
    )
}

/// What the request does, validated before any authority is spent.
enum Plan {
    List,
    Get(String),
    Change(WorkspaceAction),
}

/// Capabilities a request needs. Changing implies looking because the response
/// is the full Workspace view.
fn plan(request: AppWorkspaceRequest) -> Result<(Plan, Vec<Cap>), BrokerError> {
    let observe = Cap::unscoped(Verb::WORKSPACE_OBSERVE);
    match request {
        AppWorkspaceRequest::List {} => Ok((Plan::List, vec![observe])),
        AppWorkspaceRequest::Get { id } => {
            workspaces::validate_id(id.as_str()).map_err(BrokerError::execution)?;
            Ok((Plan::Get(id.as_str().to_owned()), vec![observe]))
        }
        AppWorkspaceRequest::Change { change } => {
            change.validate().map_err(BrokerError::execution)?;
            if !app_may(&change) {
                return Err(BrokerError::authorization(
                    "this Workspace change is available only to the owner",
                ));
            }
            Ok((
                Plan::Change(change),
                vec![observe, Cap::unscoped(Verb::WORKSPACE_MANAGE)],
            ))
        }
    }
}

fn authorize(authority: &Decision, caps: &[Cap]) -> Result<(), BrokerError> {
    authority
        .require_all(caps)
        .map(|_| ())
        .map_err(BrokerError::authorization)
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
        Plan::List => owner_surface::list_for_owner(owner),
        Plan::Get(id) => owner_surface::get_for_owner(owner, &id),
        Plan::Change(change) => {
            owner_surface::control_for_owner(
                owner,
                workspaces::ControlRequest { request: change },
                client,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/app_workspaces.rs"
    ));
}
