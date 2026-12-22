//! Typed human Workspace transport; no local context or file authority.

use super::*;
use yuos_agent_protocol::workspaces::*;

pub(crate) async fn list(endpoint: BridgeEndpoint) -> Result<WorkspaceList> {
    let (request, version) = activity_request(&endpoint, reqwest::Method::GET, &["workspaces"])?;
    let result: WorkspaceList = activity_response(request, version).await?;
    result.validate().map_err(|error| anyhow!(error))?;
    Ok(result)
}
pub(crate) async fn get(endpoint: BridgeEndpoint, id: &str) -> Result<WorkspaceView> {
    validate_id(id).map_err(|error| anyhow!(error))?;
    let (request, version) =
        activity_request(&endpoint, reqwest::Method::GET, &["workspaces", id])?;
    let result: WorkspaceView = activity_response(request, version).await?;
    result.validate().map_err(|error| anyhow!(error))?;
    anyhow::ensure!(
        result.workspace.id == id,
        "Workspace view identity mismatch"
    );
    Ok(result)
}
pub(crate) async fn control(
    endpoint: BridgeEndpoint,
    action: WorkspaceAction,
) -> Result<WorkspaceView> {
    action.validate().map_err(|error| anyhow!(error))?;
    let id = action.id().map(str::to_string);
    let revision = action.expected_revision();
    let (request, version) =
        activity_request(&endpoint, reqwest::Method::POST, &["workspaces", "control"])?;
    let result: WorkspaceView =
        activity_response(request.json(&ControlRequest { request: action }), version).await?;
    result.validate().map_err(|error| anyhow!(error))?;
    anyhow::ensure!(
        id.is_none_or(|id| id == result.workspace.id)
            && revision.is_none_or(|revision| result.workspace.revision > revision),
        "Workspace mutation acknowledgement mismatch"
    );
    Ok(result)
}
