//! Owner-bound system review requests. Only the privileged OS helper decides.

use std::path::Path;

use yuosd_client::system_review::{PermissionChoice, ReviewAction, ReviewDecision, ReviewStatus, ReviewSubmission, SystemReview};
use serde_json::{json, Value};

use crate::approvals::system_review::{self as store, ReviewKind, ReviewRecord};
use crate::approvals::{self, GrantDuration};
use crate::provenance::runtime::PackageRef;
use crate::provenance::{PackageKind, TrustStore, VerifiedPackage, VerifyOptions};

use super::administrator::{self, Password};
use super::client_identity::ClientIdentity;
use super::protocol::BrokerError;

pub(super) mod presentation;

fn invalid_input(message: impl Into<String>) -> BrokerError {
    BrokerError::execution(message).classified("invalid_system_review_request")
}

fn expected_package(params: &Value) -> Result<PackageRef, String> {
    serde_json::from_value(
        params
            .get("expected_package")
            .cloned()
            .ok_or("expected_package is required")?,
    )
    .map_err(|error| format!("invalid expected App package: {error}"))
}

#[cfg(target_os = "linux")]
fn verify_source(owner: u32, source: &Path) -> Result<VerifiedPackage, String> {
    if !source.is_absolute() {
        return Err("App review source must be an absolute path".into());
    }
    let trust = TrustStore::load_roots(&TrustStore::roots_for_owner(owner));
    let _identity = super::client_identity::FsIdentityGuard::enter(owner)?;
    let source = source
        .canonicalize()
        .map_err(|error| format!("resolve App review source as its owner: {error}"))?;
    crate::provenance::verify::verify_package(
        &source,
        &VerifyOptions::new(PackageKind::App),
        &trust,
    )
    .map_err(|error| format!("verify App review source: {error}"))
}

#[cfg(not(target_os = "linux"))]
fn verify_source(_owner: u32, _source: &Path) -> Result<VerifiedPackage, String> {
    Err("protected App review requires Linux owner filesystem isolation".into())
}

fn require_expected(package: &VerifiedPackage, expected: &PackageRef) -> Result<(), String> {
    if PackageRef::of(package) != *expected {
        return Err("App package differs from the installer's verified snapshot".into());
    }
    Ok(())
}

fn view(record: &ReviewRecord) -> Result<Value, String> {
    serde_json::to_value(presentation::app(record)?)
        .map_err(|error| format!("encode system review: {error}"))
}

pub(super) fn app_activation_confirmed(owner: u32, package: &VerifiedPackage) -> Result<bool, String> {
    if super::preinstalled::approved(package) || package.source().is_system_desktop() {
        return Ok(true);
    }
    store::has_accepted(owner, package)
}

pub(crate) fn require_app_review(
    owner: u32,
    app: &crate::apps::App,
    requester: &str,
) -> Result<(), BrokerError> {
    let package = app.require_verified().map_err(BrokerError::authorization)?;
    if app_activation_confirmed(owner, package).map_err(BrokerError::unavailable)? {
        return Ok(());
    }
    let record = store::submit(
        owner,
        ReviewKind::AppActivation,
        package,
        requester.to_string(),
    )
    .map_err(BrokerError::unavailable)?;
    if record.effective_state().map_err(BrokerError::unavailable)? == store::ReviewState::Approved {
        store::consume(owner, &record.id, package).map_err(BrokerError::authorization)?;
        return Ok(());
    }
    Err(BrokerError::authorization_required(
        "App activation is waiting for the owner's OS permission review",
        json!({
            "status": "system_review_required",
            "system_review_id": record.id,
            "app_id": app.manifest.id,
        }),
    )
    .classified("system_review_required"))
}

pub async fn prepare(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    super::app_sessions::require_non_app_caller(client)
        .await
        .map_err(BrokerError::authorization)?;
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let source = super::permissions::required_string(&params, "source").map_err(invalid_input)?;
    let expected = expected_package(&params).map_err(invalid_input)?;
    let pid = client
        .pid
        .ok_or_else(|| BrokerError::authorization("review requester pid is unavailable"))?;
    let requester = format!("uid:{owner} pid:{pid}");
    tokio::task::spawn_blocking(move || {
        let package = verify_source(owner, Path::new(&source))?;
        require_expected(&package, &expected)?;
        let record = store::submit(owner, ReviewKind::AppInstall, &package, requester)?;
        view(&record)
    })
    .await
    .map_err(|error| BrokerError::unavailable(format!("App review preparation failed: {error}")))?
    .map_err(BrokerError::authorization)
}

pub async fn pending(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100);
    if limit == 0 || limit > 100 {
        return Err(invalid_input("system review limit must be 1..100"));
    }
    super::app_sessions::require_non_app_caller(client)
        .await
        .map_err(BrokerError::authorization)?;
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let seen = params["seen"].as_array().map(|seen| {
        seen.iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>()
    });
    tokio::task::spawn_blocking(move || {
        let reviews = match seen {
            Some(seen) => presentation::wait(owner, limit as usize, &seen)?,
            None => presentation::pending(owner, limit as usize)?,
        };
        serde_json::to_value(reviews)
            .map_err(|error| format!("encode pending system reviews: {error}"))
    })
    .await
    .map_err(|error| BrokerError::unavailable(format!("read pending system reviews: {error}")))?
    .map_err(BrokerError::unavailable)
}

pub async fn show(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    super::app_sessions::require_non_app_caller(client)
        .await
        .map_err(BrokerError::authorization)?;
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let id = super::permissions::required_string(&params, "id").map_err(invalid_input)?;
    tokio::task::spawn_blocking(move || {
        serde_json::to_value(presentation::get(owner, &id)?)
            .map_err(|error| format!("encode system review: {error}"))
    })
    .await
    .map_err(|error| BrokerError::unavailable(format!("read system review: {error}")))?
    .map_err(BrokerError::authorization)
}

const HELPER_REQUIRED: &str = "system review decisions require the privileged OS approval helper";

/// A pending Yu Agent capability request owned by `owner`.
pub(super) fn agent_request(owner: u32, id: &str) -> Option<approvals::Request> {
    pending_request(owner, id).filter(is_agent_request)
}

fn pending_request(owner: u32, id: &str) -> Option<approvals::Request> {
    match approvals::presentation::legacy_get(owner, id).ok()? {
        approvals::presentation::LegacyReview::Pending(request) => Some(*request),
        _ => None,
    }
}

/// The root helper `client` just accepted `owner`'s own password.
fn authenticate(owner: u32, client: &ClientIdentity) {
    super::login_session::authenticate(owner, client);
    administrator::record(owner, client, Password::Owner);
}

/// Did this peer's desktop login or terminal session already authenticate, so
/// that it decides the owner's Yu Agent requests without another password?
pub(super) fn authenticated(client: &ClientIdentity) -> bool {
    super::login_session::authenticated(client)
        || client.uid.is_some_and(|owner| {
            administrator::reusable(owner, client, Password::Owner)
                || administrator::reusable(owner, client, Password::Administrator)
        })
}

fn is_agent_request(request: &approvals::Request) -> bool {
    request.context == Some(crate::caps::ConsentContext::Attended)
        && request.execution.is_some()
        && request.operation_digest.is_none()
        && !approvals::requires_administrator(request)
}

/// A Yu Agent command that would run as root.
fn is_root_command(request: &approvals::Request) -> bool {
    request.context == Some(crate::caps::ConsentContext::Attended)
        && request.execution.is_some()
        && request.verb == crate::caps::Verb::SYS_ROOT_EXEC.as_str()
}

/// May the owner allow this permission for the conversation that asked? Any
/// other critical one is decided every time.
pub(crate) fn conversation_request(request: &approvals::Request) -> bool {
    is_root_command(request)
        || is_agent_request(request)
            && request
                .risk
                .is_some_and(|risk| risk != crate::caps::Risk::Critical)
}

/// May `owner` allow every root command of the conversation that asked? An
/// administrator who helps a standard account approves one command at a time.
pub(super) fn root_conversation(owner: u32, request: &approvals::Request) -> bool {
    is_root_command(request) && !super::server::desktop_accounts::restricted(owner)
}

pub async fn decide(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    let peer = client.require_uid().map_err(BrokerError::authorization)?;
    // After one helper authentication, the owner's own login or terminal
    // decides its Yu Agent requests directly.
    if peer != 0 && !authenticated(client) {
        return Err(BrokerError::authorization(HELPER_REQUIRED));
    }
    let body: super::wire::requests::SystemReviewDecide = serde_json::from_value(params)
        .map_err(|_| invalid_input("invalid typed system review decision"))?;
    let client = client.clone();
    tokio::task::spawn_blocking(move || {
        use super::wire::requests::SystemReviewDecide;
        let review = match body {
            SystemReviewDecide::Typed(body) => match body.review.0 {
                ReviewSubmission::Ordinary(decision) => {
                    if peer != 0
                        && (body.owner_uid != peer
                            || body.administrator
                            || agent_request(peer, &decision.id).is_none())
                    {
                        return Err(HELPER_REQUIRED.into());
                    }
                    let review =
                        apply_decision(body.owner_uid, &decision, body.administrator, Some(&client))?;
                    if body.administrator && review.status == ReviewStatus::Completed {
                        administrator::record(body.owner_uid, &client, Password::Administrator);
                    }
                    if peer == 0 && !body.administrator {
                        authenticate(body.owner_uid, &client);
                    }
                    review
                }
                ReviewSubmission::App(decision) => {
                    if peer != 0 {
                        return Err(HELPER_REQUIRED.into());
                    }
                    let id = &decision.confirmation.id;
                    let current = presentation::get(body.owner_uid, id)?;
                    decision.validate_for(&current).map_err(|error| error.to_string())?;
                    let choices = decision.permissions.into_iter().map(|choice|
                        (choice.permission_id, choice.choice == PermissionChoice::AllowAlways)
                    ).collect();
                    let review = decide_app_permissions(body.owner_uid, id, true, choices)?;
                    if !body.administrator {
                        authenticate(body.owner_uid, &client);
                    }
                    review
                }
            },
            SystemReviewDecide::Legacy(body) => {
                if peer != 0 {
                    return Err(HELPER_REQUIRED.into());
                }
                let approve = match body.decision.as_str() {
                    "approve" => true,
                    "deny" => false,
                    _ => return Err("system review decision must be approve or deny".into()),
                };
                decide_app(body.owner_uid, body.id.as_str(), approve)?
            }
        };
        serde_json::to_value(review).map_err(|error| format!("encode system review: {error}"))
    })
    .await
    .map_err(|error| BrokerError::unavailable(format!("system review decision failed: {error}")))?
    .map_err(BrokerError::authorization)
}

fn decide_app(owner: u32, id: &str, approve: bool) -> Result<SystemReview, String> {
    decide_app_permissions(owner, id, approve, Default::default())
}

fn decide_app_permissions(
    owner: u32, id: &str, approve: bool, choices: crate::approvals::app_policy::Choices,
) -> Result<SystemReview, String> {
    let current = store::get(owner, id)?;
    let verified = if approve {
        match verify_source(owner, &current.source_dir) {
            Ok(package) => {
                if PackageRef::of(&package) != current.package {
                    store::invalidate(owner, id)?;
                    return Err("App package changed; refresh the system review".into());
                }
                Some(package)
            }
            Err(error) => {
                store::invalidate(owner, id)?;
                return Err(error);
            }
        }
    } else {
        None
    };
    presentation::app(&store::decide_with_permissions(owner, id, approve, verified.as_ref(), choices)?)
}

type Approve = fn(
    &str,
    GrantDuration,
    Option<String>,
    Option<String>,
    Option<u32>,
) -> Result<approvals::Resolved, String>;

pub(super) fn apply_decision(
    owner: u32,
    decision: &ReviewDecision,
    administrator: bool,
    login: Option<&ClientIdentity>,
) -> Result<SystemReview, String> {
    let current = presentation::get(owner, &decision.id)?;
    decision
        .validate_for(&current)
        .map_err(|error| error.to_string())?;
    #[cfg(target_os = "linux")]
    if decision.id.starts_with("ph-") {
        return super::phone_approvals::decide(owner, decision);
    }
    if decision.id.starts_with("rv-") {
        return decide_app(owner, &decision.id, decision.action != ReviewAction::Cancel);
    }
    let mut conversation = false;
    let duration = match decision.action {
        ReviewAction::Cancel => None,
        ReviewAction::ApplyChoices => {
            let [selection] = decision.choices.as_slice() else {
                return Err(
                    "a capability request requires exactly one permission selection".into(),
                );
            };
            match selection.choice {
                PermissionChoice::Deny => None,
                PermissionChoice::AllowOnce => Some(GrantDuration::Once),
                PermissionChoice::AllowSession => Some(GrantDuration::Session),
                PermissionChoice::AllowConversation => {
                    let request = pending_request(owner, &decision.id)
                        .filter(conversation_request)
                        .ok_or("only a Yu Agent conversation can keep this permission")?;
                    conversation = true;
                    // The conversation keeps root commands; no grant for one lasts.
                    Some(if is_root_command(&request) {
                        GrantDuration::Once
                    } else {
                        GrantDuration::Session
                    })
                }
                PermissionChoice::AllowForever => Some(GrantDuration::Forever),
                PermissionChoice::Restore => {
                    let approvals::presentation::LegacyReview::Pending(request) =
                        approvals::presentation::legacy_get(owner, &decision.id)?
                    else {
                        return Err("App permission restoration is no longer pending".into());
                    };
                    super::app_permissions::validate_approval(&request)?;
                    Some(GrantDuration::Forever)
                }
                PermissionChoice::Ask | PermissionChoice::AllowAlways => {
                    return Err("this request does not support ask policy".into())
                }
            }
        }
        _ => {
            return Err("capability requests cannot confirm App installation or activation".into())
        }
    };
    let by = Some(format!("uid:{owner}"));
    let approve: Approve = if administrator {
        approvals::approve_for_owner_as_administrator
    } else {
        approvals::approve_for_owner
    };
    let resolved = match duration {
        Some(duration) => approve(&decision.id, duration, by, None, Some(owner))?,
        None => approvals::deny_for_owner(&decision.id, by, None, Some(owner))?,
    };
    if conversation {
        allow_conversation(owner, &resolved.request, approve);
    // A Yu Agent "Allow for Session" lasts for this desktop login.
    } else if let (Some(GrantDuration::Session | GrantDuration::Forever), Some(client), false) =
        (duration, login, administrator)
    {
        if is_agent_request(&resolved.request) {
            if let Some(verb) = crate::caps::Verb::parse(&resolved.request.verb) {
                let cap = crate::caps::Cap::new(verb, resolved.request.scope.clone());
                super::login_session::allow(owner, client, &cap);
            }
        }
    }
    presentation::legacy(
        owner,
        approvals::presentation::LegacyReview::Resolved(Box::new(resolved)),
    )
}

/// Allow the approved permission, for every target, in the conversation that
/// asked, including the requests already waiting there.
fn allow_conversation(owner: u32, approved: &approvals::Request, approve: Approve) {
    let Some(verb) = crate::caps::Verb::parse(&approved.verb) else {
        return;
    };
    let conversation = super::agents::root_session(&approved.session);
    super::login_session::allow_conversation(owner, &conversation, verb);
    for waiting in approvals::list_pending_for_owner(Some(owner)) {
        if waiting.verb != approved.verb
            || !conversation_request(&waiting)
            || super::agents::root_session(&waiting.session) != conversation
        {
            continue;
        }
        if let Err(error) = approve(
            &waiting.id,
            GrantDuration::Once,
            Some(format!("uid:{owner}")),
            None,
            Some(owner),
        ) {
            tracing::warn!(id = %waiting.id, %error, "could not approve a waiting request");
        }
    }
}

pub async fn consume(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    super::app_sessions::require_non_app_caller(client)
        .await
        .map_err(BrokerError::authorization)?;
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let id = super::permissions::required_string(&params, "id").map_err(invalid_input)?;
    let source = super::permissions::required_string(&params, "source").map_err(invalid_input)?;
    let expected = expected_package(&params).map_err(invalid_input)?;
    tokio::task::spawn_blocking(move || {
        let package = verify_source(owner, Path::new(&source))?;
        require_expected(&package, &expected)?;
        let review = store::get(owner, &id)?;
        if review.kind == ReviewKind::AppInstall && !review.permission_choices.is_empty() {
            return Err("App installation choices must be committed by the OS installer".into());
        }
        view(&store::consume(owner, &id, &package)?)
    })
    .await
    .map_err(|error| BrokerError::unavailable(format!("consume system review: {error}")))?
    .map_err(BrokerError::authorization)
}

pub async fn cancel(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    super::app_sessions::require_non_app_caller(client)
        .await
        .map_err(BrokerError::authorization)?;
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let body: super::wire::requests::SystemReviewCancel = serde_json::from_value(params)
        .map_err(|_| invalid_input("invalid owner cancellation request"))?;
    tokio::task::spawn_blocking(move || {
        use super::wire::requests::SystemReviewCancel;
        let review = match body {
            SystemReviewCancel::Typed(body) => {
                if body.review.0.action != ReviewAction::Cancel {
                    return Err(
                        "the owner cancellation route cannot grant permissions or confirm an App"
                            .into(),
                    );
                }
                apply_decision(owner, &body.review.0, false, None)?
            }
            SystemReviewCancel::Legacy(body) => decide_app(owner, body.id.as_str(), false)?,
        };
        serde_json::to_value(review).map_err(|error| format!("encode cancelled review: {error}"))
    })
    .await
    .map_err(|error| BrokerError::unavailable(format!("cancel system review: {error}")))?
    .map_err(BrokerError::authorization)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/system_review.rs"
    ));
}
