//! Phone approvals: enrollment and signed decisions, all judged by yuosd.

use axum::{extract::Path, http::StatusCode, Json};
use serde_json::{json, Value};

use super::yuosd::{request, ApiError, RpcError};
use crate::yuosd::phone_approvals::ENROLLMENT_CODE_VERSION;
use crate::yuosd::routes::Command;

type Reply = Result<Json<Value>, (StatusCode, Json<Value>)>;

async fn call(command: Command, params: Value) -> Reply {
    request(command, params)
        .await
        .map(Json)
        .map_err(RpcError::into_api_error)
}

pub async fn list() -> Reply {
    call(Command::PhoneApprovalList, json!({})).await
}

pub async fn enroll(Json(body): Json<Value>) -> Reply {
    if body["code_version"].as_u64() != Some(ENROLLMENT_CODE_VERSION) {
        return Err((
            StatusCode::UPGRADE_REQUIRED,
            Json(json!({"code": "version_mismatch", "error": "请更新手机上的 Yu"})),
        ));
    }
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
    if let Some(revision) = body["revision"]
        .as_str()
        .and_then(|text| text.parse::<u64>().ok())
    {
        body["revision"] = json!(revision);
    }
    call(Command::PhoneApprovalChallenge, body).await
}

pub async fn challenge_agent(Json(body): Json<Value>) -> Reply {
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
