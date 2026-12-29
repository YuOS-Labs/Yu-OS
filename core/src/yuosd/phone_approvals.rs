//! Phones the owner allowed to approve requests.
//!
//! A phone holds a P-256 key that its hardware uses only after Face ID, a
//! fingerprint or the screen lock. The public key is stored here, root-only,
//! once the owner confirmed it on this computer through the approval helper.
//! Each approval signs one statement describing exactly the shown request;
//! statements live in memory, expire after a minute and work once. Permanent
//! grants, administrator requests and App reviews stay on the computer.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use yuosd_client::system_review::{
    PermissionChoice, PermissionSelection, ReviewAction, ReviewDecision, ReviewDetail, ReviewKind,
    ReviewStatus, ReviewSubject, SystemReview,
};

use super::client_identity::ClientIdentity;
use super::external_agents;
use super::protocol::BrokerError;
use super::system_review::{apply_decision, presentation};
use super::wire::requests as body;
use crate::i18n::{tr, LocalizedStr};

#[cfg(not(test))]
pub(super) const ROOT: &str = "/var/lib/yuos/phone-approvals";
#[cfg(test)]
pub(super) const ROOT: TestRoot = TestRoot;

/// Unit tests keep phones in their own temporary data directory. Without one
/// they stop here, so none can reach the computer's real phones.
#[cfg(test)]
pub(super) struct TestRoot;

#[cfg(test)]
impl From<TestRoot> for PathBuf {
    fn from(_: TestRoot) -> Self {
        let data = std::env::var_os("YUOS_DATA_DIR").map(PathBuf::from);
        data.filter(|data| data.starts_with(std::env::temp_dir()))
            .expect("phone approval tests need YUOS_DATA_DIR in a temporary directory")
            .join("phone-approvals")
    }
}

const MAX_BYTES: u64 = 64 * 1024;
const MAX_PHONES: usize = 16;
const MAX_CHALLENGES: usize = 256;
const ENROLLMENT_SECS: u64 = 5 * 60;
pub(crate) const ENROLLMENT_CODE_VERSION: u64 = 2;
const CHALLENGE_LIFETIME: Duration = Duration::from_secs(60);
const NOT_AVAILABLE: LocalizedStr =
    LocalizedStr::new("This phone request is no longer available").zh("此手机请求已不再可用");
const ON_COMPUTER: LocalizedStr =
    LocalizedStr::new("Decide this request on the computer").zh("请在电脑上决定此请求");

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Method {
    Face,
    Fingerprint,
    Passcode,
}

impl Method {
    fn label(self) -> LocalizedStr {
        match self {
            Self::Face => LocalizedStr::new("Face unlock").zh("面容解锁"),
            Self::Fingerprint => LocalizedStr::new("Fingerprint").zh("指纹"),
            Self::Passcode => LocalizedStr::new("Screen lock passcode").zh("锁屏密码"),
        }
    }

    fn allows(self, choice: PermissionChoice) -> bool {
        match choice {
            PermissionChoice::AllowOnce => true,
            PermissionChoice::AllowSession => self != Self::Passcode,
            _ => false,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Phone {
    id: String,
    name: String,
    public_key: String,
    method: Method,
    added_at: u64,
}

#[derive(Clone, Deserialize, Serialize)]
struct Enrollment {
    phone: Phone,
    status: ReviewStatus,
}

#[derive(Default, Deserialize, Serialize)]
struct Store {
    phones: Vec<Phone>,
    /// The latest enrollment, kept after its decision so the phone sees it.
    enrollment: Option<Enrollment>,
}

enum Decision {
    Review(ReviewDecision),
    /// One request of an external coding agent, answered through the owner's
    /// desktop Agent bridge.
    Agent {
        session: String,
        request_id: String,
        option_id: String,
    },
}

struct Challenge {
    owner: u32,
    phone: String,
    decision: Decision,
    statement: Vec<u8>,
    issued: Instant,
}

static CHALLENGES: Mutex<BTreeMap<String, Challenge>> = Mutex::new(BTreeMap::new());

fn path(owner: u32) -> PathBuf {
    PathBuf::from(ROOT).join(format!("{owner}.json"))
}

fn load(owner: u32) -> Result<Store, String> {
    Ok(
        crate::approvals::presentation::read_owned_json(&path(owner), MAX_BYTES)?
            .unwrap_or_default(),
    )
}

fn update<T>(
    owner: u32,
    change: impl FnOnce(&mut Store) -> Result<T, String>,
) -> Result<T, String> {
    crate::storage::ensure_private_dir(&PathBuf::from(ROOT)).map_err(|error| error.to_string())?;
    let path = path(owner);
    crate::filelock::with_exclusive_path_lock(&path, || {
        let mut store = load(owner)?;
        let result = change(&mut store)?;
        let bytes = serde_json::to_vec(&store).map_err(|error| error.to_string())?;
        crate::agent::util::atomic_write_with_fsync(&path, &bytes)
            .map_err(|error| format!("save phone approvals: {error}"))?;
        Ok(result)
    })
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn random_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn decode_point(public_key: &str) -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD
        .decode(public_key)
        .ok()
        .filter(|point| point.len() == 65 && point[0] == 4)
        .ok_or_else(|| "the phone sent an invalid public key".into())
}

/// Both devices derive the comparison code locally from the same raw fields.
fn match_code(id: &str, point: &[u8], method: Method, name: &str) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let method = match method {
        Method::Face => "face",
        Method::Fingerprint => "fingerprint",
        Method::Passcode => "passcode",
    };
    let mut hash = Sha256::new();
    for field in [
        b"yuos-phone-enrollment-code-v2".as_slice(),
        id.as_bytes(),
        point,
        method.as_bytes(),
        name.as_bytes(),
    ] {
        hash.update((field.len() as u32).to_be_bytes());
        hash.update(field);
    }
    let digest = hash.finalize();
    let bits = digest[..10]
        .iter()
        .fold(0u128, |bits, byte| (bits << 8) | u128::from(*byte));
    let code: String = (0..16)
        .map(|index| ALPHABET[(bits >> (75 - index * 5)) as usize & 31] as char)
        .collect();
    format!(
        "{}-{}-{}-{}",
        &code[..4],
        &code[4..8],
        &code[8..12],
        &code[12..]
    )
}

fn status(enrollment: &Enrollment) -> ReviewStatus {
    if enrollment.status == ReviewStatus::Pending
        && now() >= enrollment.phone.added_at + ENROLLMENT_SECS
    {
        ReviewStatus::Expired
    } else {
        enrollment.status
    }
}

fn view(owner: u32, enrollment: &Enrollment) -> Result<SystemReview, String> {
    let status = status(enrollment);
    let phone = &enrollment.phone;
    let point = decode_point(&phone.public_key)?;
    let code = match_code(&phone.id, &point, phone.method, &phone.name);
    let detail = |label: &str, value: &str| ReviewDetail {
        label: label.into(),
        value: value.into(),
    };
    presentation::stamped(owner, |locale| {
        Ok(SystemReview {
            schema_version: yuosd_client::system_review::SCHEMA_VERSION,
            id: phone.id.clone(),
            revision: 0,
            kind: ReviewKind::PhoneApproval,
            status,
            status_message: None,
            subject: ReviewSubject {
                app_id: None,
                name: phone.name.clone(),
                version: None,
                publisher: None,
            },
            initiator: format!("uid:{owner}"),
            task_id: None,
            context: vec![
                detail("Code", &code),
                detail("Unlock method", phone.method.label().get(locale)),
            ],
            permissions: Vec::new(),
            disclosures: Vec::new(),
            changes: None,
            contract_digest: None,
            actions: if status == ReviewStatus::Pending {
                vec![ReviewAction::Cancel, ReviewAction::ConfirmPhone]
            } else {
                Vec::new()
            },
            requires_administrator: false,
        })
    })
}

pub(super) fn get_view(owner: u32, id: &str) -> Result<SystemReview, String> {
    let enrollment = load(owner)?
        .enrollment
        .filter(|enrollment| enrollment.phone.id == id)
        .ok_or_else(|| NOT_AVAILABLE.current())?;
    view(owner, &enrollment)
}

pub(super) fn pending_view(owner: u32) -> Result<Option<(u64, SystemReview)>, String> {
    load(owner)?
        .enrollment
        .filter(|enrollment| status(enrollment) == ReviewStatus::Pending)
        .map(|enrollment| Ok((enrollment.phone.added_at, view(owner, &enrollment)?)))
        .transpose()
}

pub(super) fn decide(owner: u32, decision: &ReviewDecision) -> Result<SystemReview, String> {
    let enrollment = update(owner, |store| {
        let enrollment = store
            .enrollment
            .as_mut()
            .filter(|enrollment| {
                enrollment.phone.id == decision.id && status(enrollment) == ReviewStatus::Pending
            })
            .ok_or_else(|| NOT_AVAILABLE.current())?;
        if decision.action == ReviewAction::ConfirmPhone {
            if store.phones.len() >= MAX_PHONES {
                return Err(tr(
                    "Remove a phone before adding another",
                    "请先移除一部手机，再添加另一部",
                )
                .into());
            }
            enrollment.status = ReviewStatus::Completed;
            store.phones.push(enrollment.phone.clone());
        } else {
            enrollment.status = ReviewStatus::Cancelled;
        }
        Ok(enrollment.clone())
    })?;
    view(owner, &enrollment)
}

async fn owner_call<B, F>(
    params: Value,
    client: &ClientIdentity,
    run: F,
) -> Result<Value, BrokerError>
where
    B: serde::de::DeserializeOwned + Send + 'static,
    F: FnOnce(u32, B) -> Result<Value, String> + Send + 'static,
{
    super::app_sessions::require_non_app_caller(client)
        .await
        .map_err(BrokerError::authorization)?;
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let body = serde_json::from_value(params)
        .map_err(|error| BrokerError::authorization(format!("invalid phone approval: {error}")))?;
    tokio::task::spawn_blocking(move || run(owner, body))
        .await
        .map_err(|error| BrokerError::unavailable(format!("phone approval failed: {error}")))?
        .map_err(BrokerError::authorization)
}

pub async fn list(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    owner_call(params, client, |owner, _: body::NoBody| {
        let store = load(owner)?;
        let phones: Vec<Value> = store
            .phones
            .iter()
            .map(|phone| {
                json!({
                    "id": phone.id,
                    "name": phone.name,
                    "method": phone.method,
                    "added_at": phone.added_at,
                })
            })
            .collect();
        let enrollment = store
            .enrollment
            .as_ref()
            .map(|enrollment| json!({"id": enrollment.phone.id, "status": status(enrollment)}));
        Ok(json!({"phones": phones, "enrollment": enrollment}))
    })
    .await
}

fn prepare_enrollment(body: body::PhoneApprovalEnroll) -> Result<(Enrollment, Value), String> {
    if body.code_version != ENROLLMENT_CODE_VERSION {
        return Err("unsupported enrollment code version".into());
    }
    let public_key = body.public_key.as_str();
    decode_point(public_key)?;
    let name = body.name.as_str();
    if name.is_empty() || name.trim() != name {
        return Err("the phone sent an invalid name".into());
    }
    let phone = Phone {
        id: format!("ph-{}", random_id()),
        name: name.into(),
        method: serde_json::from_value(json!(body.method))
            .map_err(|_| "unknown phone unlock method")?,
        public_key: public_key.into(),
        added_at: now(),
    };
    let result = json!({"id": phone.id, "expires_at": phone.added_at + ENROLLMENT_SECS});
    let enrollment = Enrollment {
        phone,
        status: ReviewStatus::Pending,
    };
    Ok((enrollment, result))
}

pub async fn enroll(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    owner_call(params, client, |owner, body: body::PhoneApprovalEnroll| {
        let (enrollment, result) = prepare_enrollment(body)?;
        update(owner, |store| {
            store.enrollment = Some(enrollment);
            Ok(())
        })?;
        Ok(result)
    })
    .await
}

pub async fn remove(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    owner_call(params, client, |owner, body: body::SystemReviewId| {
        update(owner, |store| {
            store.phones.retain(|phone| phone.id != body.id.as_str());
            if let Some(enrollment) = store.enrollment.as_mut().filter(|enrollment| {
                enrollment.phone.id == body.id.as_str()
                    && status(enrollment) == ReviewStatus::Pending
            }) {
                enrollment.status = ReviewStatus::Cancelled;
            }
            Ok(())
        })?;
        Ok(json!({"id": body.id}))
    })
    .await
}

fn enrolled(owner: u32, id: &str) -> Result<Phone, String> {
    load(owner)?
        .phones
        .into_iter()
        .find(|phone| phone.id == id)
        .ok_or_else(|| {
            tr(
                "This phone may not approve requests on this computer",
                "此手机不能批准这台电脑上的请求",
            )
            .into()
        })
}

/// Remembers `statement` until the phone signs it, once.
fn issue(
    owner: u32,
    phone: Phone,
    decision: Decision,
    id: String,
    statement: Value,
) -> Result<Value, String> {
    let statement = statement.to_string().into_bytes();
    let result = json!({"challenge": id, "statement": URL_SAFE_NO_PAD.encode(&statement)});
    let mut challenges = CHALLENGES.lock().unwrap_or_else(PoisonError::into_inner);
    challenges.retain(|_, challenge| challenge.issued.elapsed() < CHALLENGE_LIFETIME);
    if challenges.len() >= MAX_CHALLENGES {
        return Err(tr(
            "Too many approvals are waiting for a phone",
            "等待手机批准的请求过多",
        )
        .into());
    }
    challenges.insert(
        id,
        Challenge {
            owner,
            phone: phone.id,
            decision,
            statement,
            issued: Instant::now(),
        },
    );
    Ok(result)
}

pub async fn challenge(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    owner_call(
        params,
        client,
        |owner, body: body::PhoneApprovalChallenge| {
            let phone = enrolled(owner, body.phone.as_str())?;
            let review = presentation::get(owner, body.id.as_str())?;
            let choice: PermissionChoice = serde_json::from_value(json!(body.choice))
                .map_err(|_| "unknown permission choice")?;
            let [permission] = review.permissions.as_slice() else {
                return Err(ON_COMPUTER.current().into());
            };
            if review.kind != ReviewKind::Capability
                || review.requires_administrator
                || !phone.method.allows(choice)
            {
                return Err(ON_COMPUTER.current().into());
            }
            let decision = ReviewDecision {
                id: review.id.clone(),
                revision: body.revision,
                action: ReviewAction::ApplyChoices,
                choices: vec![PermissionSelection {
                    permission_id: permission.id.clone(),
                    choice,
                }],
            };
            decision
                .validate_for(&review)
                .map_err(|error| error.to_string())?;
            let id = random_id();
            let statement = json!({
                "purpose": "yuos-phone-approval-v1",
                "challenge": id,
                "computer": crate::sysinfo::hostname(),
                "id": review.id,
                "revision": review.revision.to_string(),
                "label": permission.label,
                "target": permission.scope.description,
                "risk": permission.risk,
                "choice": choice,
            });
            issue(owner, phone, Decision::Review(decision), id, statement)
        },
    )
    .await
}

/// Only single-use permission is offered; a lasting one stays on the computer.
pub async fn challenge_agent(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    owner_call(
        params,
        client,
        |owner, body: body::PhoneApprovalChallengeAgent| {
            let phone = enrolled(owner, body.phone.as_str())?;
            let session = body.session.as_str();
            let request_id = body.request.as_str();
            let request = external_agents::pending_permission(owner, session, request_id)?;
            let option = request["options"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|option| option["kind"] == "allow_once")
                .ok_or_else(|| ON_COMPUTER.current())?;
            let option_id = option["id"].as_str().ok_or("the request has no option")?;
            let id = random_id();
            let statement = json!({
                "purpose": "yuos-phone-agent-permission-v1",
                "challenge": id,
                "computer": crate::sysinfo::hostname(),
                "session": session,
                "id": request_id,
                "label": request["title"],
                "choice": "allow_once",
            });
            let decision = Decision::Agent {
                session: session.into(),
                request_id: request_id.into(),
                option_id: option_id.into(),
            };
            issue(owner, phone, decision, id, statement)
        },
    )
    .await
}

pub async fn sign(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    owner_call(params, client, |owner, body: body::PhoneApprovalSign| {
        let challenge = CHALLENGES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(body.challenge.as_str())
            .filter(|challenge| {
                challenge.owner == owner && challenge.issued.elapsed() < CHALLENGE_LIFETIME
            })
            .ok_or_else(|| tr("This approval expired. Try again.", "此批准已过期，请重试。"))?;
        let phone = enrolled(owner, &challenge.phone)?;
        verify(
            &phone.public_key,
            &challenge.statement,
            body.signature.as_str(),
        )?;
        let decision = match &challenge.decision {
            Decision::Review(decision) => decision,
            Decision::Agent {
                session,
                request_id,
                option_id,
            } => {
                external_agents::decide_permission(owner, session, request_id, option_id)?;
                return Ok(json!({"id": request_id, "status": ReviewStatus::Completed}));
            }
        };
        let review = apply_decision(owner, decision, false)?;
        Ok(json!({"id": review.id, "status": review.status}))
    })
    .await
}

fn verify(public_key: &str, statement: &[u8], signature: &str) -> Result<(), String> {
    let decode = |text: &str| {
        URL_SAFE_NO_PAD
            .decode(text)
            .map_err(|error| error.to_string())
    };
    ring::signature::UnparsedPublicKey::new(
        &ring::signature::ECDSA_P256_SHA256_ASN1,
        decode(public_key)?,
    )
    .verify(statement, &decode(signature)?)
    .map_err(|_| tr("The phone's signature is not valid", "手机的签名无效").into())
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/phone_approvals.rs"
    ));
}
