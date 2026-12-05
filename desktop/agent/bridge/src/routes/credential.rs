use crate::api_error::ApiError;
use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub struct LoadRequest {
    namespace: String,
    name: String,
}

/// Decrypts a credential with the signed-in user's keyring on behalf of root
/// `yuosd`, which cannot reach the session keyring itself.
pub async fn load(Json(request): Json<LoadRequest>) -> Result<Json<Value>, ApiError> {
    let output = tokio::process::Command::new("/usr/local/bin/yu")
        .args(["credential", "load", "--namespace", &request.namespace, &request.name])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|error| ApiError::bad_gateway(error.to_string()))?;
    if !output.status.success() {
        return Err(ApiError::bad_gateway(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let value: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| ApiError::bad_gateway(error.to_string()))?;
    Ok(Json(json!({ "value": value.get("value").cloned().unwrap_or(Value::Null) })))
}
