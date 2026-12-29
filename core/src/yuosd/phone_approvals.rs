//! Phones the owner allowed to approve requests.
//!
//! A phone holds a P-256 key that its hardware uses only after Face ID, a
//! fingerprint or the screen lock. The public key is stored here, root-only,
//! once the owner confirmed it on this computer through the approval helper.
//! Each approval signs one statement describing exactly the shown request;
//! statements live in memory, expire after a minute and work once. A request
//! that changed since, or that a statement cannot show whole, is refused with
//! an [`ApprovalCode`] the phone acts on. Permanent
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
pub(crate) const STATEMENT_VERSION: u64 = 2;
const MAX_STATEMENT_BYTES: usize = 64 * 1024;
const CHALLENGE_SECS: u64 = 60;
const CHALLENGE_LIFETIME: Duration = Duration::from_secs(CHALLENGE_SECS);
const NOT_AVAILABLE: LocalizedStr =
    LocalizedStr::new("This phone request is no longer available").zh("此手机请求已不再可用");
const ON_COMPUTER: LocalizedStr =
    LocalizedStr::new("Decide this request on the computer").zh("请在电脑上决定此请求");
const TOO_LONG: LocalizedStr =
    LocalizedStr::new("This request is too long to show in full and can only be declined")
        .zh("内容过长，无法完整显示，只能拒绝");
const CHANGED: LocalizedStr =
    LocalizedStr::new("The request changed. Review it again.").zh("请求已变化，请重新查看。");
const NOT_PENDING: LocalizedStr =
    LocalizedStr::new("This request was already answered or cancelled").zh("此请求已处理或已取消");
const EXPIRED: LocalizedStr =
    LocalizedStr::new("This approval expired. Try again.").zh("此批准已过期，请重试。");

/// Why an approval was refused, in the words the phone acts on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ApprovalCode {
    Changed,
    ComputerOnly,
    TooLong,
    Expired,
    NotPending,
}

impl ApprovalCode {
    const ALL: [Self; 5] =
        [Self::Changed, Self::ComputerOnly, Self::TooLong, Self::Expired, Self::NotPending];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Changed => "approval_changed",
            Self::ComputerOnly => "approval_computer_only",
            Self::TooLong => "approval_too_long",
            Self::Expired => "approval_expired",
            Self::NotPending => "approval_not_pending",
        }
    }

    pub(crate) const fn http_status(self) -> u16 {
        match self {
            Self::Changed | Self::ComputerOnly | Self::TooLong => 409,
            Self::Expired => 410,
            Self::NotPending => 404,
        }
    }

    /// The known code in the `code` field of a structured error, if any.
    pub(crate) fn of(error: &Value) -> Option<Self> {
        let code = error["code"].as_str()?;
        Self::ALL.into_iter().find(|known| known.as_str() == code)
    }
}

/// A refused call. Only a known code ever accompanies the message.
#[derive(Debug)]
pub(crate) struct Refusal {
    pub(super) code: Option<ApprovalCode>,
    pub(super) message: String,
}

impl Refusal {
    pub(super) fn new(code: ApprovalCode, message: impl Into<String>) -> Self {
        Self { code: Some(code), message: message.into() }
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self { code: None, message }
    }
}

impl From<&str> for Refusal {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.message
    }
}

impl From<Refusal> for BrokerError {
    fn from(refusal: Refusal) -> Self {
        match refusal.code {
            Some(code) => Self::with_data(refusal.message, json!({"code": code.as_str()}))
                .classified(code.as_str()),
            None => Self::authorization(refusal.message),
        }
    }
}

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
        operation_sha256: String,
    },
}

/// When a statement was issued, read once for its text and its challenge.
#[derive(Clone, Copy)]
struct Issued {
    instant: Instant,
    at: u64,
}

impl Issued {
    fn now() -> Self {
        Self { instant: Instant::now(), at: now() }
    }

    fn expires_at(self) -> u64 {
        self.at + CHALLENGE_SECS
    }

    /// The monotonic clock stops while the computer sleeps and the wall clock
    /// can be set back, so the minute must not have passed on either.
    fn is_live(self, elapsed: Duration, now: u64) -> bool {
        elapsed < CHALLENGE_LIFETIME && now < self.expires_at()
    }
}

/// What the phone signs, as JSON. `subject` holds the fields of the request.
#[derive(Serialize)]
struct Statement<'a, T> {
    purpose: &'a str,
    challenge: &'a str,
    phone: &'a str,
    computer: String,
    issued_at: u64,
    expires_at: u64,
    choice: PermissionChoice,
    #[serde(flatten)]
    subject: T,
}

impl<'a, T: Serialize> Statement<'a, T> {
    fn build(
        issued: Issued,
        purpose: &'a str,
        challenge: &'a str,
        phone: &'a Phone,
        choice: PermissionChoice,
        subject: T,
    ) -> Result<Value, String> {
        serde_json::to_value(Self {
            purpose,
            challenge,
            phone: &phone.id,
            computer: crate::sysinfo::hostname(),
            issued_at: issued.at,
            expires_at: issued.expires_at(),
            choice,
            subject,
        })
        .map_err(|error| format!("encode approval statement: {error}"))
    }
}

struct Challenge {
    owner: u32,
    phone: String,
    decision: Decision,
    statement: Vec<u8>,
    issued: Issued,
}

impl Challenge {
    fn is_live(&self) -> bool {
        self.issued.is_live(self.issued.instant.elapsed(), now())
    }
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
    F: FnOnce(u32, B) -> Result<Value, Refusal> + Send + 'static,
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
        .map_err(BrokerError::from)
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
    issued: Issued,
) -> Result<Value, Refusal> {
    let statement = statement.to_string().into_bytes();
    if statement.len() > MAX_STATEMENT_BYTES {
        // The computer still shows the whole request.
        return Err(Refusal::new(ApprovalCode::ComputerOnly, ON_COMPUTER.current()));
    }
    let result = json!({"challenge": id, "statement": URL_SAFE_NO_PAD.encode(&statement)});
    let mut challenges = CHALLENGES.lock().unwrap_or_else(PoisonError::into_inner);
    challenges.retain(|_, challenge| challenge.is_live());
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
            issued,
        },
    );
    Ok(result)
}

/// The review `id` while it still waits in the `revision` the phone showed.
fn waiting_review(owner: u32, id: &str, revision: u64) -> Result<SystemReview, Refusal> {
    use crate::approvals::{status_for_owner, RequestStatus};

    let not_pending = || Refusal::new(ApprovalCode::NotPending, NOT_PENDING.current());
    let review = presentation::get(owner, id).map_err(|error| {
        // Another decision may be moving the request right now.
        if status_for_owner(id, Some(owner)) == RequestStatus::Pending {
            error.into()
        } else {
            not_pending()
        }
    })?;
    match review.status {
        ReviewStatus::Pending | ReviewStatus::Stale if review.revision != revision => {
            Err(Refusal::new(ApprovalCode::Changed, CHANGED.current()))
        }
        ReviewStatus::Pending => Ok(review),
        _ => Err(not_pending()),
    }
}

pub async fn challenge(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    owner_call(
        params,
        client,
        |owner, body: body::PhoneApprovalChallenge| {
            let phone = enrolled(owner, body.phone.as_str())?;
            let review = waiting_review(owner, body.id.as_str(), body.revision)?;
            review.validate().map_err(|error| error.to_string())?;
            let choice: PermissionChoice = serde_json::from_value(json!(body.choice))
                .map_err(|_| "unknown permission choice")?;
            let on_computer =
                || Refusal::new(ApprovalCode::ComputerOnly, ON_COMPUTER.current());
            if review.kind != ReviewKind::Capability
                || review.requires_administrator
                || !phone.method.allows(choice)
            {
                return Err(on_computer());
            }
            let display = review
                .capability_display()
                .map_err(|error| error.to_string())?
                .ok_or_else(on_computer)?;
            let decision = ReviewDecision {
                id: review.id.clone(),
                revision: body.revision,
                action: ReviewAction::ApplyChoices,
                choices: vec![PermissionSelection {
                    permission_id: display.id.clone(),
                    choice,
                }],
            };
            decision
                .validate_for(&review)
                .map_err(|error| error.to_string())?;
            let id = random_id();
            let issued = Issued::now();
            let purpose = "yuos-phone-approval-v2";
            let statement = Statement::build(issued, purpose, &id, &phone, choice, display)?;
            issue(owner, phone, Decision::Review(decision), id, statement, issued)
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
            match request["review"].as_str() {
                Some("phone") => {}
                Some("computer") => {
                    return Err(Refusal::new(ApprovalCode::ComputerOnly, ON_COMPUTER.current()))
                }
                Some("none") => {
                    return Err(Refusal::new(ApprovalCode::TooLong, TOO_LONG.current()))
                }
                _ => return Err(external_agents::MALFORMED.into()),
            }
            let operation_sha256 = body.operation_sha256.as_str();
            if request["operation_sha256"].as_str() != Some(operation_sha256) {
                return Err(Refusal::new(ApprovalCode::Changed, CHANGED.current()));
            }
            let operation_json = request["operation_json"]
                .as_str()
                .filter(|json| crate::crypto::sha256_hex(json.as_bytes()) == operation_sha256)
                .ok_or(external_agents::MALFORMED)?;
            let option = request["options"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|option| option["kind"] == "allow_once")
                .ok_or_else(|| Refusal::new(ApprovalCode::ComputerOnly, ON_COMPUTER.current()))?;
            let option_id = option["id"].as_str().ok_or("the request has no option")?;
            let id = random_id();
            let issued = Issued::now();
            let statement = Statement::build(
                issued,
                "yuos-phone-agent-permission-v2",
                &id,
                &phone,
                PermissionChoice::AllowOnce,
                json!({
                    "session": session,
                    "id": request_id,
                    "option_id": option_id,
                    "operation_json": operation_json,
                    "operation_sha256": operation_sha256,
                }),
            )?;
            let decision = Decision::Agent {
                session: session.into(),
                request_id: request_id.into(),
                option_id: option_id.into(),
                operation_sha256: operation_sha256.into(),
            };
            issue(owner, phone, decision, id, statement, issued)
        },
    )
    .await
}

pub async fn sign(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    owner_call(params, client, |owner, body: body::PhoneApprovalSign| {
        let id = body.challenge.as_str();
        let mut challenges = CHALLENGES.lock().unwrap_or_else(PoisonError::into_inner);
        // Another user's attempt must not use up this one.
        let owned = challenges.get(id).is_some_and(|challenge| challenge.owner == owner);
        let challenge = owned.then(|| challenges.remove(id)).flatten();
        drop(challenges);
        let challenge = challenge
            .filter(Challenge::is_live)
            .ok_or_else(|| Refusal::new(ApprovalCode::Expired, EXPIRED.current()))?;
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
                operation_sha256,
            } => {
                external_agents::decide_permission(
                    owner,
                    session,
                    request_id,
                    option_id,
                    operation_sha256,
                )?;
                return Ok(json!({"id": request_id, "status": ReviewStatus::Completed}));
            }
        };
        waiting_review(owner, &decision.id, decision.revision)?;
        let review = apply_decision(owner, decision, false).map_err(|error| {
            // The request may have changed or been answered in between.
            waiting_review(owner, &decision.id, decision.revision)
                .err()
                .unwrap_or_else(|| error.into())
        })?;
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
