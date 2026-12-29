use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use crate::yuosd::phone_approvals::ApprovalCode;
use crate::yuosd::protocol::Request;
use crate::yuosd::routes::Command;

pub type ApiError = (StatusCode, Json<Value>);

pub async fn request(command: Command, params: Value) -> Result<Value, RpcError> {
    let request = Request::build(command, params);
    let response = crate::yuosd::client::request(crate::yuosd::config::socket_path(), request)
        .await
        .map_err(|error| RpcError {
            status: StatusCode::BAD_GATEWAY,
            message: error.to_string(),
            approval: None,
        })?;
    if response.ok {
        response.result.ok_or_else(|| RpcError {
            status: StatusCode::BAD_GATEWAY,
            message: "yuosd returned no result".to_string(),
            approval: None,
        })
    } else {
        let data = response.error.as_ref().and_then(|error| error.data.as_ref());
        Err(RpcError {
            status: StatusCode::BAD_REQUEST,
            approval: data.and_then(ApprovalCode::of),
            message: response
                .error
                .map(|error| error.message)
                .unwrap_or_else(|| "yuosd request failed".to_string()),
        })
    }
}

#[derive(Debug)]
pub struct RpcError {
    status: StatusCode,
    message: String,
    approval: Option<ApprovalCode>,
}

impl RpcError {
    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn into_api_error(self) -> ApiError {
        (self.status, Json(json!({ "error": self.message })))
    }

    /// For the phone approval routes: a known approval code sets the status
    /// and is reported. Other failures look the same as elsewhere.
    pub fn into_approval_error(self) -> ApiError {
        let Some(code) = self.approval else {
            return self.into_api_error();
        };
        (
            StatusCode::from_u16(code.http_status()).unwrap_or(self.status),
            Json(json!({ "error": self.message, "code": code.as_str() })),
        )
    }
}
