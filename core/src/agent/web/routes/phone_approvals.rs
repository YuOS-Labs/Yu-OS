//! Phone approvals: enrollment and signed decisions, all judged by yuosd.

use axum::{extract::Path, http::StatusCode, Json};
use serde_json::{json, Value};

use super::yuosd::{request, ApiError, RpcError};
use crate::yuosd::phone_approvals::{ENROLLMENT_CODE_VERSION, STATEMENT_VERSION};
use crate::yuosd::routes::Command;

type Reply = Result<Json<Value>, (StatusCode, Json<Value>)>;

async fn call(command: Command, params: Value) -> Reply {
    request(command, params)
        .await
        .map(Json)
        .map_err(RpcError::into_approval_error)
}

/// An older phone must update: it does not know what this version requires.
fn require_version(body: &Value, field: &str, version: u64) -> Result<(), ApiError> {
    if body[field].as_u64() == Some(version) {
        return Ok(());
    }
    Err((
        StatusCode::UPGRADE_REQUIRED,
        Json(json!({"code": "version_mismatch", "error": "请更新手机上的 Yu"})),
    ))
}

pub async fn list() -> Reply {
    call(Command::PhoneApprovalList, json!({})).await
}

pub async fn enroll(Json(body): Json<Value>) -> Reply {
    require_version(&body, "code_version", ENROLLMENT_CODE_VERSION)?;
    call(Command::PhoneApprovalEnroll, body)
        .await
        .map_err(enrollment_error)
}

fn enrollment_error((status, Json(mut error)): ApiError) -> ApiError {
    error["code"] = json!(if status == StatusCode::BAD_REQUEST {
        "invalid_enrollment"
    } else {
        "broker_unavailable"
    });
    (status, Json(error))
}

pub async fn remove(Path(id): Path<String>) -> Reply {
    call(Command::PhoneApprovalRemove, json!({"id": id})).await
}

/// The revision travels as text because JavaScript cannot hold every u64.
pub async fn challenge(Json(mut body): Json<Value>) -> Reply {
    require_version(&body, "statement_version", STATEMENT_VERSION)?;
    if let Some(revision) = body["revision"]
        .as_str()
        .and_then(|text| text.parse::<u64>().ok())
    {
        body["revision"] = json!(revision);
    }
    call(Command::PhoneApprovalChallenge, body).await
}

pub async fn challenge_agent(Json(body): Json<Value>) -> Reply {
    require_version(&body, "statement_version", STATEMENT_VERSION)?;
    call(Command::PhoneApprovalChallengeAgent, body).await
}

pub async fn sign(Json(body): Json<Value>) -> Reply {
    call(Command::PhoneApprovalSign, body).await
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/web/routes/phone_approvals.rs"
    ));
}
