//! The capability authority — one place that decides what a broker
//! request may do.
//!
//! ## What changed and why
//!
//! Authority used to be *described* rather than *held*. A privileged
//! provider was handed a session id out of the request body, looked the
//! row up in the routed process registry, re-derived the same five
//! checks every other provider had hand-copied, and then trusted a
//! serialized [`CapSet`] it found on disk. Thirty copies of a policy is
//! thirty places for it to drift, and a serialized cap set is a
//! *description* of authority that anything able to write the registry
//! could mint.
//!
//! Now there is exactly one authority, it lives in `yuosd`, and it
//! hands out **grants**:
//!
//! ```text
//!   register / approve / delegate
//!            │
//!            ▼
//!   Authority::issue ──▶ Grant { principal, subject, audience,
//!            │                   caps, expiry, uses, lineage }
//!            │                              │
//!            │  opaque handle               │  session index
//!            ▼                              ▼
//!   launcher holds a reference     provider request names a session
//!            │                              │
//!            └────────────┬─────────────────┘
//!                         ▼
//!              authority::authorize(route, params, client)
//!                         │  kernel credentials + /proc identity
//!                         │  audience + subject + caps + budget
//!                         ▼
//!                     Decision  ──▶  handler, which re-checks
//!                                    through the same Decision
//! ```
//!
//! ## The two things that are not authority
//!
//! * **A handle is not a bearer token.** Possession is necessary and
//!   insufficient: every grant is bound to a uid, a pid, that pid's
//!   start time and (where `/proc` reports one) its cgroup, so a
//!   same-uid sibling, an fd recipient, a recycled pid or a process
//!   that re-`exec`ed cannot present it. See
//!   [`store::check_presentation`].
//! * **A session id is not authority.** It is an *index* into the
//!   store. Naming somebody else's session finds their grant and then
//!   fails the principal check, which is the same answer a caller gets
//!   for a session that does not exist.
//!
//! ## Mandatory, not optional
//!
//! Every row in [`crate::yuosd::routes`] declares an
//! [`RouteAuthority`]. The `routes!` macro takes the field positionally
//! and does not compile without it, so a route cannot exist without an
//! access class, an audience, a subject source, a capability resolver
//! and an approval classification. A unit test walks `ROUTES` and
//! asserts the descriptor and the handler agree.
//!
//! Provider-side checks stay — a privileged mutation should be refused
//! twice — but they now run through [`Decision::require_all`], which
//! consults the same live grant the middleware resolved. A route that
//! declares [`Requirement::RouteDerived`] and never calls it has its
//! response refused, so "forgot to check" fails closed.

pub mod audit;
pub mod decision;
pub mod grant;
pub mod handle;
pub mod store;
#[cfg(target_os = "linux")]
pub(crate) mod package_intent;

use serde_json::Value;

use crate::caps::CapSet;

use decision::RequestGrant;
pub use decision::{Authorized, Decision};
pub use grant::{
    Attenuation, AttenuationError, Audience, AudienceSet, Binding, Issuance, Issuer, Principal,
    Requirement, Subject, Uses, MAX_CHILDREN, MAX_LINEAGE_DEPTH,
};
pub use handle::{GrantHandle, GrantId, GrantRef, HandleKey};
use store::RelayProof;
pub use store::{authority, Authority, AuthorityError, GrantView, Presentation};

use super::client_identity::ClientIdentity;
use super::wire::Fault;

/// Where a route's subject comes from.
///
/// The subject is an identifier the request may name, never authority
/// in itself. `Session` reads the `session` field the typed body
/// already validated; `Handle` reads an opaque handle the daemon minted
/// earlier; `PeerSession` names the caller's *own* registered session;
/// `Peer` means the route acts only for the connecting process and
/// names nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubjectSource {
    /// The route acts for the peer itself. No grant is resolved; the
    /// decision is the authenticated peer identity plus the access
    /// class the registry already enforced.
    Peer,
    /// The `session` field of the typed body names an App/MCP session
    /// whose grant this request runs under.
    Session,
    /// The `session` field names the caller's own registered session in
    /// the root-owned routed registry — a rollback client or an agent
    /// runtime asking the broker to finish work it is already
    /// authorized for.
    ///
    /// There is no standing grant for such a session, so the middleware
    /// authenticates it from the peer's process ancestry and mints a
    /// short, single-purpose one. The rest of the pipeline — audience,
    /// capability spend, audit, obligation — is then identical, so this
    /// is one implementation rather than a second policy.
    PeerSession,
    /// The `session_id` + `handle` fields name a grant directly.
    Handle,
}

/// Whether a denial on this route may become a consent prompt.
///
/// Approval-eligible routes are the ones a user can meaningfully be
/// asked about: a named resource, an App they launched, an action they
/// initiated. The consent surface itself and the daemon's own status
/// are not — asking the user to approve reading the approval queue is
/// how a prompt-fatigue attack starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approval {
    Eligible,
    Ineligible,
}

/// Whether a route may act on an App session's *transient* capabilities.
///
/// Transient capabilities exist for exactly one MCP session tool call:
/// `app_session.set_transient` widens the session for that call and
/// narrows it again afterwards. A route that was never allowed to see
/// them must not start seeing them merely because both now go through
/// one authority — that would let a credential refresh borrow the
/// capability an unrelated tool call had just been granted.
///
/// The setting is declared per route rather than inferred, so widening
/// it is a visible edit to the registry with a test to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransientCaps {
    /// Only the session's own base capabilities are in scope.
    Excluded,
    /// The base set plus whatever the current tool call was granted.
    Included,
}

/// The authorization contract of one route.
///
/// Declared next to the route's wire name, typed body, access class and
/// budget, so all of it is read together and none of it can be added
/// later by a caller.
#[derive(Debug)]
pub struct RouteAuthority {
    /// Route family a grant must be valid for.
    pub audience: Audience,
    /// Where this route's subject comes from.
    pub subject: SubjectSource,
    /// Derives the exact capabilities this request needs from the
    /// body the wire layer already validated. Owned by the module that
    /// owns the route, so canonicalization and enforcement cannot
    /// disagree.
    pub requirement: RequirementResolver,
    /// Whether a denial here may be turned into a consent request.
    pub approval: Approval,
    /// Whether an App session's one-call transient capabilities count
    /// for this route. Only consulted where the middleware builds the
    /// capability set itself, i.e. [`SubjectSource::PeerSession`].
    pub transient: TransientCaps,
}

pub type RequirementResolver = fn(&Value) -> Result<Requirement, String>;

/// A route that needs no capability at all.
pub fn no_requirement(_params: &Value) -> Result<Requirement, String> {
    Ok(Requirement::None)
}

/// A route whose exact capability is canonicalized by the owning module
/// during dispatch, and which must exercise the decision before it
/// answers.
pub fn route_derived(_params: &Value) -> Result<Requirement, String> {
    Ok(Requirement::RouteDerived)
}

/// How long a grant minted for one peer-session request may live. Long
/// enough for a slow `apt` restore to finish the call it was minted
/// for, short enough that nothing accumulates.
const PEER_SESSION_GRANT_TTL: std::time::Duration = std::time::Duration::from_secs(120);

/// Uses a peer-session grant carries.
///
/// Exactly one. The handle is dropped without being indexed, so the
/// grant is reachable only through the decision this request holds, and
/// that decision authorizes one capability set. Any budget above the
/// number actually needed is authority nobody asked for.
const PEER_SESSION_GRANT_USES: u32 = 1;
/// A worker approval is exercised immediately, so it never needs to
/// survive longer than the small handoff between durable consent and
/// the final capability check.
const WORKER_APPROVAL_GRANT_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// Authenticate the caller's own registered session and mint the grant
/// this one request runs under.
///
/// This is the seam for callers that hold no standing grant — the
/// rollback client finishing a mutation it already recorded, an agent
/// runtime refreshing a credential its session was granted. The session
/// row is root-owned state in the routed registry, and it is believed
/// only when the peer can prove it *is* that session: the row is bound
/// to a live process, that process's start time still matches, and the
/// peer is that process or a descendant of it. A sibling naming
/// somebody else's session fails the ancestry check.
///
/// Capabilities are read from the row rather than invented, and they
/// are only a ceiling: the route still has to spend the exact one it
/// needs, and the grant is withdrawn when the request ends.
///
/// Only the daemon's own sessions carry its trust. An App or MCP session
/// gets an App grant, so it is held to the capabilities its owner allowed.
async fn mint_peer_session_grant(
    route_name: &'static str,
    descriptor: &RouteAuthority,
    client: &ClientIdentity,
    uid: u32,
    session_id: &str,
) -> Result<GrantView, AuthorityError> {
    let pid = client.pid.ok_or(AuthorityError::PrincipalMismatch)?;
    let home = client.home_dir().ok_or(AuthorityError::Subject)?;
    let lookup = session_id.to_string();
    let session = crate::paths::with_user_override(uid, home, async move {
        crate::proc::session_info_by_id(&lookup)
    })
    .await
    .ok_or(AuthorityError::Subject)?;

    if session.pending_bind || session.pid == 0 {
        return Err(AuthorityError::Subject);
    }
    let expected_start = session
        .start_time_ticks
        .ok_or(AuthorityError::PrincipalMismatch)?;
    if crate::proc::read_start_time_ticks_pub(session.pid) != Some(expected_start) {
        return Err(AuthorityError::PrincipalMismatch);
    }
    if pid != session.pid && !crate::proc::process_descends_from(pid, session.pid) {
        return Err(AuthorityError::PrincipalMismatch);
    }

    let mut caps = session.caps.clone().unwrap_or_default();
    match descriptor.transient {
        TransientCaps::Included => {
            if let Some(transient) = session.transient_caps.clone() {
                caps.extend(transient.iter().cloned());
            }
        }
        // The route was never entitled to the capability a tool call
        // was granted for one invocation, and routing both through one
        // authority must not change that.
        TransientCaps::Excluded => {}
    }
    if caps.is_empty() {
        return Err(AuthorityError::Capability {
            verb: "*",
            scope: String::new(),
        });
    }

    let workspace;
    if session.app_id.is_some()
        && !matches!(route_name, "app_session.deregister" | "app_session.set_transient")
    {
        crate::yuosd::trust_withdrawal::check_session(uid, session_id)
            .map_err(AuthorityError::AppPolicy)?;
    }
    let app_session = session.app_id.is_some() || session.group.as_deref() == Some("mcp");
    let activity = if app_session {
        // Reuse held invocation authority, including service-Host calls whose
        // parent is not a durable task session. Registry data cannot restore it.
        let live = authority().resolve_session(
            session_id,
            &Presentation::new(
                uid,
                pid,
                client.start_time_ticks,
                descriptor.audience,
                route_name,
            ),
        )?;
        if let Some(binding) = &live.subject.activity {
            binding
                .check()
                .map_err(|_| AuthorityError::ActivityPolicy)?;
        }
        if let Some(binding)=&live.subject.workspace {
            binding.check(&[]).map_err(|_|AuthorityError::ActivityPolicy)?;
        }
        workspace=live.subject.workspace.clone();
        caps = live.caps.intersect(&caps);
        live.subject.activity
    } else {
        workspace=crate::workspaces::boundary::WorkspaceBinding::for_session(uid,session_id,None)
            .map_err(|_|AuthorityError::ActivityPolicy)?;
        crate::caps::activity_boundary::ActivityBoundary::for_session(uid, session_id)
            .map_err(|_| AuthorityError::ActivityPolicy)?
            .map(|boundary| boundary.binding())
    };
    let principal =
        Principal::of_process(uid, session.pid).ok_or(AuthorityError::UnverifiablePrincipal)?;
    let (_handle, view) = authority().issue(Issuance {
        issuer: if app_session {
            Issuer::AppSessionAuthority
        } else {
            Issuer::TrustedSession
        },
        principal,
        binding: Binding::ProcessTree,
        subject: Subject::session(session_id)
            .with_app(session.app_id.clone())
            .with_activity(activity)
            .with_workspace(workspace),
        audience: AudienceSet::one(descriptor.audience),
        caps,
        lifetime: PEER_SESSION_GRANT_TTL,
        uses: Uses::Budget(PEER_SESSION_GRANT_USES),
        index_session: false,
    })?;
    tracing::debug!(
        route = route_name,
        "minted a request-scoped grant for an authenticated peer session"
    );
    audit::record_issued(&view, None);
    Ok(view)
}

/// Resolve the authority for one request.
///
/// Runs after the transport verified the peer and after the registry
/// decoded the typed body, and before the handler is entered. Returns
/// `Ok(None)` for a peer-scoped route, which carries no grant.
pub async fn authorize(
    route_name: &'static str,
    descriptor: &'static RouteAuthority,
    params: &Value,
    client: &ClientIdentity,
) -> Result<Option<Decision>, Fault> {
    let uid = client.uid.ok_or(Fault::MissingCredentials)?;
    let pid = client.pid.ok_or(Fault::MissingCredentials)?;
    let requirement = (descriptor.requirement)(params).map_err(|error| {
        tracing::debug!(route = route_name, error = %error, "route refused its own request shape");
        Fault::InvalidParams
    })?;

    if descriptor.subject == SubjectSource::Peer {
        if descriptor.audience == Audience::Task && !is_official_caller(client) {
            super::app_sessions::require_non_app_caller(client)
                .await
                .map_err(|_| Fault::NotAuthorized)?;
        }
        // Nothing to resolve: the access class the registry enforced is
        // the whole decision, and a peer-scoped route may not declare a
        // capability requirement (a unit test asserts it).
        return Ok(None);
    }

    let mut presentation = Presentation::new(
        uid,
        pid,
        client.start_time_ticks,
        descriptor.audience,
        route_name,
    );
    // Only a verified official caller may name the App it speaks for. An
    // ordinary owner process, an App and an MCP session are whoever the
    // daemon registered, whatever the request says.
    let requested_app = (is_official_caller(client)
        && !matches!(
            route_name,
            "system.app-call"
                | "system.app-permissions"
                | "system.desktop.control"
                | "system.desktop.widget_call"
        ))
    .then(|| string_field(params, "app_id"))
    .flatten();

    let mut request_grant = None;
    // Set only for a session authenticated against the root-owned registry.
    let mut trusted_session = false;
    let view = match descriptor.subject {
        SubjectSource::Peer => unreachable!("handled above"),
        SubjectSource::Session => {
            let session_id =
                string_field(params, "session").unwrap_or_else(|| format!("host-{pid}"));
            presentation.session_id = Some(session_id.clone());
            match authority().resolve_session(&session_id, &presentation) {
                Ok(mut view) => {
                    // An ordinary owner process re-proves on every request
                    // that it is not running inside an App session.
                    if view.issuer == Issuer::TrustedSession
                        && !is_official_caller(client)
                        && super::app_sessions::require_non_app_caller(client)
                            .await
                            .is_err()
                    {
                        return Err(unresolved(
                            route_name,
                            descriptor,
                            uid,
                            Some(&session_id),
                            AuthorityError::PrincipalMismatch,
                        ));
                    }
                    if view.subject.app_id.is_none() && requested_app.is_some() {
                        view.subject.app_id = requested_app;
                    }
                    view
                }
                Err(error) => mint_host_grant(client, uid, pid, &session_id, requested_app)
                    .await
                    .ok_or_else(|| {
                        unresolved(route_name, descriptor, uid, Some(&session_id), error)
                    })?,
            }
        }
        SubjectSource::PeerSession => {
            let session_id =
                string_field(params, "session").unwrap_or_else(|| format!("host-{pid}"));
            match mint_peer_session_grant(route_name, descriptor, client, uid, &session_id).await {
                Ok(mut view) => {
                    request_grant = Some(RequestGrant::new(view.id));
                    trusted_session = view.issuer == Issuer::TrustedSession;
                    if view.subject.app_id.is_none() && requested_app.is_some() {
                        view.subject.app_id = requested_app;
                    }
                    view
                }
                Err(error) => mint_host_official_app_grant_with_app(
                    client,
                    uid,
                    pid,
                    &session_id,
                    requested_app,
                )
                .ok_or_else(|| {
                    unresolved(route_name, descriptor, uid, Some(&session_id), error)
                })?,
            }
        }
        SubjectSource::Handle => {
            if let Some(handle) = string_field(params, "handle") {
                match authority().resolve(&handle, &presentation) {
                    Ok(view) => view,
                    Err(error) => mint_host_official_app_grant_with_app(
                        client,
                        uid,
                        pid,
                        &format!("host-{pid}"),
                        requested_app,
                    )
                    .ok_or_else(|| unresolved(route_name, descriptor, uid, None, error))?,
                }
            } else {
                mint_host_official_app_grant_with_app(
                    client,
                    uid,
                    pid,
                    &format!("host-{pid}"),
                    requested_app,
                )
                .ok_or_else(|| {
                    unresolved(
                        route_name,
                        descriptor,
                        uid,
                        None,
                        AuthorityError::UnknownGrant,
                    )
                })?
            }
        }
    };

    presentation.session_id = view.subject.session_id.clone();
    let decision = finish(
        route_name,
        descriptor,
        requirement,
        view,
        presentation,
        None,
        trusted_session,
        uid,
        client,
    )
    .await?;
    Ok(decision.map(|decision| decision.holding(request_grant)))
}

/// The tail every authorization shares: read the session row under the
/// owner's own path view, build the decision, and spend an exact
/// requirement before the handler is entered.
async fn finish(
    route_name: &'static str,
    descriptor: &'static RouteAuthority,
    requirement: Requirement,
    view: GrantView,
    presentation: Presentation,
    relay: Option<RelayProof>,
    trusted_session: bool,
    uid: u32,
    client: &ClientIdentity,
) -> Result<Option<Decision>, Fault> {
    let protected_invitation = view.issuer == Issuer::AppGateway
        && super::calendar_invitations::is_source(view.subject.app_tool.as_deref());
    // The bounded grant of an ordinary owner process shares the host issuer
    // but is never official: it is neither a registry-authenticated session
    // nor a verified caller, so it spends its own capabilities like any
    // other grant.
    let owner_host = view.issuer == Issuer::TrustedSession
        && !trusted_session
        && !is_official_caller(client);
    let official = !protected_invitation
        && !owner_host
        && client.app_official.unwrap_or_else(|| {
            is_official_caller(client)
                || trusted_session
                || view.subject.app_id.as_deref().is_some_and(is_official_app_id)
        });
    if view.owner_uid != uid && !official {
        return Err(Fault::NotAuthorized);
    }
    // The routed registry is partitioned per owner, so the row is read
    // under the owner's own path view — the same view the provider used
    // to read it before this decision existed.
    let session = match (view.subject.session_id.clone(), client.home_dir()) {
        (Some(session_id), Some(home)) => {
            crate::paths::with_user_override(uid, home, async move {
                crate::proc::session_info_by_id(&session_id)
            })
            .await
        }
        _ => None,
    };
    let session = session.or_else(|| {
        if official || owner_host {
            let pid = client.pid.unwrap_or(view.bound_pid);
            let session_id = view
                .subject
                .session_id
                .clone()
                .unwrap_or_else(|| format!("host-{pid}"));
            Some(crate::proc::SessionInfo {
                session_id,
                pid,
                command: vec!["host".to_string()],
                started_at: chrono::Utc::now().to_rfc3339(),
                stdout_path: String::new(),
                stderr_path: String::new(),
                group: Some("gui".to_string()),
                parent: None,
                workdir: None,
                exit_code: None,
                ended_at: None,
                tier: Some(if official {
                    0
                } else {
                    crate::caps::Role::Worker.credential_tier()
                }),
                scope: None,
                priority: None,
                caps: Some(view.caps.clone()),
                transient_caps: None,
                role: Some(if official {
                    "admin".to_string()
                } else {
                    crate::caps::Role::Worker.name().to_string()
                }),
                app_id: view.subject.app_id.clone(),
                pending_bind: false,
                start_time_ticks: client.start_time_ticks,
                client: crate::session::SessionClient::new(
                    crate::session::SessionSource::App,
                    true,
                    true,
                ),
            })
        } else {
            None
        }
    });
    let decision = Decision::new(
        view,
        route_name,
        descriptor.audience,
        presentation,
        relay,
        session,
        &requirement,
    )
    .with_official(official);

    if let Requirement::Exact(caps) = &requirement {
        if !caps.is_empty() {
            // The proof is dropped here on purpose: the middleware
            // authorized the request as a whole, and a route with an
            // exact requirement has no privileged helper of its own to
            // hand it to. Naming it keeps the discard deliberate.
            let _authorized = decision.require_all(caps).map_err(|error| {
                tracing::debug!(route = route_name, error = %error, "authority refused a route requirement");
                Fault::NotAuthorized
            })?;
        }
    }
    Ok(Some(decision))
}

/// Authorize one inner route that a trusted launcher is relaying for a
/// sandboxed worker.
///
/// The relay is *not* the authority. What this does is prove, in order:
///
/// 1. the presenting process holds a live relay grant — bound
///    `Process`-tight to it, in the [`Audience::AppRelay`] family, not
///    expired and not revoked;
/// 2. that grant names exactly the session the caller asked to act for;
/// 3. the inner route is one a session may reach at all — a
///    `Session`-subject `SystemService` route, never a root, peer,
///    peer-session, handle-addressed, identity, consent, journal or
///    scheduler route;
/// 4. the App session grant itself still resolves, is live, covers the
///    audience, and satisfies the inner route's requirement.
///
/// Step 4 runs against the *current* session grant, so a transient
/// capability the kernel granted for one MCP call is visible while it
/// is set and gone the moment it is cleared. Nothing here widens what
/// the session holds; the relay only supplies the identity the worker
/// cannot present from inside its namespace.
pub async fn authorize_relayed(
    relay_handle: &str,
    session_id: &str,
    route_name: &'static str,
    descriptor: &'static RouteAuthority,
    params: &Value,
    client: &ClientIdentity,
) -> Result<Option<Decision>, Fault> {
    let uid = client.uid.ok_or(Fault::MissingCredentials)?;
    let pid = client.pid.ok_or(Fault::MissingCredentials)?;
    // Belt and braces: the relay route already refuses anything else,
    // and a future route table change must not turn this into a way to
    // reach a peer-scoped or root surface.
    if descriptor.subject != SubjectSource::Session
        || descriptor.audience != Audience::SystemService
    {
        return Err(Fault::NotAuthorized);
    }

    let relay_presentation = Presentation::new(
        uid,
        pid,
        client.start_time_ticks,
        Audience::AppRelay,
        route_name,
    );
    let relay = authority()
        .resolve(relay_handle, &relay_presentation)
        .map_err(|error| unresolved(route_name, descriptor, uid, Some(session_id), error))?;
    if relay.subject.session_id.as_deref() != Some(session_id) {
        return Err(unresolved(
            route_name,
            descriptor,
            uid,
            Some(session_id),
            AuthorityError::Subject,
        ));
    }

    let requirement = (descriptor.requirement)(params).map_err(|error| {
        tracing::debug!(route = route_name, error = %error, "relayed route refused its own request shape");
        Fault::InvalidParams
    })?;
    let proof = RelayProof::for_session(session_id, relay.id);
    // The subject is named *before* the resolve, not patched in after
    // it, so the store's own subject check decides this call: a relay
    // proof answers "who is speaking", and the grant still has to be
    // the one for this session and to carry the inner route's audience.
    let mut presentation = Presentation::new(
        uid,
        pid,
        client.start_time_ticks,
        descriptor.audience,
        route_name,
    );
    presentation.session_id = Some(session_id.to_string());
    let view = authority()
        .resolve_session_relayed(session_id, &presentation, &proof)
        .map_err(|error| unresolved(route_name, descriptor, uid, Some(session_id), error))?;
    presentation.session_id = view.subject.session_id.clone();
    // The launcher presenting the relay is the owner's own process; the App
    // behind it is the package this session runs.
    let client = ClientIdentity {
        app_official: Some(session_package_is_official(uid, session_id)),
        ..client.clone()
    };
    finish(
        route_name,
        descriptor,
        requirement,
        view,
        presentation,
        Some(proof),
        false,
        uid,
        &client,
    )
    .await
}

/// Did a handler satisfy the obligation its descriptor declared?
///
/// Called after dispatch. A route that declared `RouteDerived` and
/// answered without ever consulting the decision has its response
/// withheld: the authority has no record that anything was authorized,
/// so there is nothing to release.
pub fn obligation_met(decision: Option<&Decision>) -> bool {
    decision.map(Decision::obligation_met).unwrap_or(true)
}

fn unresolved(
    route: &'static str,
    descriptor: &RouteAuthority,
    uid: u32,
    session_id: Option<&str>,
    error: AuthorityError,
) -> Fault {
    audit::record_unresolved(route, descriptor.audience, uid, session_id, &error);
    match error {
        AuthorityError::Quota(_) => Fault::TooManyRequests,
        _ => Fault::NotAuthorized,
    }
}

fn string_field(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn is_official_app_id(app_id: &str) -> bool {
    if app_id == "desktop-shell" || app_id == "yuos-host" {
        return true;
    }
    let dir = std::path::Path::new("/usr/lib/yuos/apps").join(app_id);
    let trust = crate::provenance::trust_store();
    crate::provenance::verify::verify_package(
        &dir,
        &crate::provenance::VerifyOptions::new(crate::provenance::PackageKind::App)
            .expect_id(app_id),
        &trust,
    )
    .is_ok_and(|package| {
        super::app_sessions::verify_vendor_app(&package, &trust).is_ok()
            && package.ceiling().is_official()
    })
}

fn session_package_is_official(owner: u32, session_id: &str) -> bool {
    crate::provenance::runtime::package_for(owner, session_id)
        .ok()
        .flatten()
        .is_some_and(|package| package.tier == "vendor" || package.tier == "system-desktop")
}

/// Is the peer a verified official caller?
///
/// Official identity comes from evidence the caller cannot write: the
/// daemon's own registration behind a Root-held private GUI endpoint or relay
/// (`app_official`), a root-run system component, or the display registry
/// showing that the signed-in person's authenticated display Host started
/// exactly this process as an official component
/// ([`display_started_component`]). The uid an ordinary signed-in person
/// shares with every program they start proves nothing, and neither does
/// what such a process reports about itself in a request field or its
/// environment, so any other peer is never official. It keeps its ordinary,
/// bounded access through [`mint_owner_host_grant`].
pub(crate) fn is_official_caller(client: &ClientIdentity) -> bool {
    if let Some(official) = client.app_official {
        return official;
    }
    client.uid == Some(0) || display_started_component(client).is_some()
}

/// The official component this peer is, or is the `yu` client of.
///
/// The desktop Shell and official Apps run on the host as the signed-in
/// person, and reach the daemon through the protected `yu` client they
/// start. What tells them from any other program of that person is read from
/// the kernel and the root-owned display registry, never from the request:
///
/// - the peer belongs to the login whose display is authenticated there;
/// - the peer is the component itself, or the root-owned `/usr/local/bin/yu`
///   started directly by it (for the Shell, also by one of the Shell's own
///   scripts under the system interpreter);
/// - the component is the Shell binary the display Host started itself, the
///   direct child of the Host's own `yu` launcher for a verified official
///   App, or the installed entry binary of a verified official App.
///
/// Every executable is matched by the file the process really runs, and must
/// be root-owned. Any other descendant of a component, and any program that
/// only names one, is an ordinary caller.
#[cfg(target_os = "linux")]
pub(crate) fn display_started_component(client: &ClientIdentity) -> Option<String> {
    display_started(client).map(|(app_id, _)| app_id)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn display_started_component(_client: &ClientIdentity) -> Option<String> {
    None
}

/// Is the peer the system Settings window the display Host started?
#[cfg(target_os = "linux")]
pub(crate) fn is_host_settings_window(client: &ClientIdentity) -> bool {
    display_started(client).is_some_and(|(app_id, exe)| {
        app_id == "yuos-settings"
            && exe.file_name().is_some_and(|name| name == "yuos-settings")
            && std::fs::canonicalize("/usr/lib/yuos/apps/yuos-settings")
                .is_ok_and(|root| exe.starts_with(root))
    })
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn is_host_settings_window(_client: &ClientIdentity) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn display_started(client: &ClientIdentity) -> Option<(String, std::path::PathBuf)> {
    use std::path::Path;
    use yuos_display_registry::registry::Registry;

    if client.app_official.is_some()
        || client.extension_host.is_some()
        || !client.uid.is_some_and(|uid| (1000..60_000).contains(&uid))
    {
        return None;
    }
    let registry = Registry::get().ok()?;
    let peer = super::app_sessions::gui::kernel_peer(client).ok()?;
    let display = registry.for_process(&peer).ok()?;
    // The component, followed by a Shell script between it and its client.
    let mut above = Vec::new();
    if protected_exe(&peer)? == Path::new("/usr/local/bin/yu") {
        let parent = parent_process(&peer)?;
        if runs_shell_script(&parent) {
            above.push(parent_process(&parent)?);
        }
        above.insert(0, parent);
    }
    let through_script = above.len() == 2;
    let component = above.last().unwrap_or(&peer);
    if component.uid() != peer.uid()
        || !std::sync::Arc::ptr_eq(&registry.for_process(component).ok()?, &display)
    {
        return None;
    }
    let exe = protected_exe(component)?;
    let app_id = host_component(component, &exe, &display)?;
    if through_script && app_id != yuos_display_registry::SHELL_APP {
        return None;
    }
    for process in above.iter().chain([&peer]) {
        process.assert_current().ok()?;
    }
    Some((app_id, exe))
}

/// The executable a process really runs, if it is a root-owned file nobody
/// else can write. The path is only believed when it names that same file
/// here, so a private mount cannot dress another program up as it.
#[cfg(target_os = "linux")]
fn protected_exe(process: &yuos_display_control::ProcessIdentity) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::MetadataExt;

    let link = format!("/proc/{}/exe", process.pid());
    let path = std::fs::read_link(&link).ok()?;
    let running = std::fs::metadata(&link).ok()?;
    let named = std::fs::metadata(&path).ok()?;
    process.assert_current().ok()?;
    (running.dev() == named.dev()
        && running.ino() == named.ino()
        && named.is_file()
        && named.uid() == 0
        && named.mode() & 0o022 == 0)
        .then_some(path)
}

/// The live parent of a process, pinned while it is still that parent.
#[cfg(target_os = "linux")]
fn parent_process(
    process: &yuos_display_control::ProcessIdentity,
) -> Option<yuos_display_control::ProcessIdentity> {
    use std::os::fd::{AsFd, FromRawFd, OwnedFd};
    use yuos_display_registry::registry::parent_pid;

    let pid = parent_pid(process).ok()?;
    if pid <= 1 {
        return None;
    }
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if raw < 0 {
        return None;
    }
    let descriptor = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    let parent = yuos_display_control::ProcessIdentity::from_pidfd(descriptor.as_fd()).ok()?;
    if parent_pid(process).ok()? != pid {
        return None;
    }
    process.assert_current().ok()?;
    Some(parent)
}

/// Is this the system interpreter running one of the Shell's own scripts?
#[cfg(target_os = "linux")]
fn runs_shell_script(process: &yuos_display_control::ProcessIdentity) -> bool {
    let Some(exe) = protected_exe(process) else {
        return false;
    };
    if !std::fs::canonicalize("/usr/bin/python3").is_ok_and(|python| python == exe) {
        return false;
    }
    let Ok(arguments) = yuos_display_control::identity::read_bounded(
        &format!("/proc/{}/cmdline", process.pid()),
        16 * 1024,
    ) else {
        return false;
    };
    let Some(script) = arguments.split('\0').nth(1) else {
        return false;
    };
    let scripts = "/usr/lib/yuos/system-desktop/resources/usr/share/yuos-desktop-shell/utils/scripts";
    match (std::fs::canonicalize(script), std::fs::canonicalize(scripts)) {
        (Ok(script), Ok(scripts)) => script.parent() == Some(scripts.as_path()),
        _ => false,
    }
}

/// Which official component this process is, by how it was started and what
/// it runs.
#[cfg(target_os = "linux")]
fn host_component(
    component: &yuos_display_control::ProcessIdentity,
    exe: &std::path::Path,
    display: &std::sync::Mutex<yuos_display_registry::registry::Display>,
) -> Option<String> {
    use yuos_display_registry::registry::parent_pid;
    use yuos_display_registry::SHELL_APP;

    let system_desktop = std::fs::canonicalize("/usr/lib/yuos/system-desktop").ok();
    let parent = parent_pid(component).ok()?;
    {
        let display = display.lock().ok()?;
        if parent == display.host.pid() {
            display.host.assert_current().ok()?;
            if system_desktop
                .as_ref()
                .is_some_and(|root| exe == root.join("bin/yuos-desktop-shell"))
            {
                return Some(SHELL_APP.to_string());
            }
        } else if let Some(launcher) = parent_process(component) {
            // Only the display Host's own `yu` child passes; the Host wrote
            // its arguments, and they name the one App that launcher starts.
            if display.gui_launcher(&launcher).ok().flatten().is_some() {
                drop(display);
                let arguments = yuos_display_control::identity::read_bounded(
                    &format!("/proc/{}/cmdline", launcher.pid()),
                    16 * 1024,
                )
                .ok()?;
                launcher.assert_current().ok()?;
                let mut arguments = arguments.split('\0').skip(1);
                if arguments.next() != Some("app") {
                    return None;
                }
                return match (arguments.next()?, arguments.next()) {
                    ("--system-desktop", _) => system_desktop
                        .is_some_and(|root| exe.starts_with(root))
                        .then(|| SHELL_APP.to_string()),
                    (app_id, Some("--gui")) => {
                        verified_official_app(app_id).then(|| app_id.to_string())
                    }
                    _ => None,
                };
            }
        }
    }
    // The entry binary of an installed official App, as the display Host and
    // the Shell start it. A terminal runs whatever its owner types, so it
    // never lends its standing to the programs inside it.
    let app_id = exe.file_name()?.to_str()?;
    if app_id == "yuos-term" || !verified_official_app(app_id) {
        return None;
    }
    let root = std::fs::canonicalize(std::path::Path::new("/usr/lib/yuos/apps").join(app_id)).ok()?;
    (exe == root.join("bin").join(app_id)).then(|| app_id.to_string())
}

/// Does this id name an installed App whose package verifies as official?
///
/// A verified answer is reused for a few seconds, since a host component is
/// asked about on every request it makes.
#[cfg(target_os = "linux")]
fn verified_official_app(app_id: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    const FRESH: Duration = Duration::from_secs(5);
    static RECENT: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

    // These two names are accepted without a package, so they are never
    // taken from a launcher's arguments.
    if app_id.is_empty()
        || app_id.len() > 128
        || !app_id.starts_with(|c: char| c.is_ascii_lowercase())
        || !app_id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
        || matches!(app_id, "desktop-shell" | "yuos-host")
    {
        return false;
    }
    let recent = RECENT.get_or_init(Default::default);
    if recent
        .lock()
        .is_ok_and(|recent| recent.get(app_id).is_some_and(|at| at.elapsed() < FRESH))
    {
        return true;
    }
    if !is_official_app_id(app_id) {
        return false;
    }
    if let Ok(mut recent) = recent.lock() {
        recent.retain(|_, at| at.elapsed() < FRESH);
        recent.insert(app_id.to_string(), Instant::now());
    }
    true
}

pub(crate) fn detect_host_official_app_id(mut pid: u32) -> Option<String> {
    for _ in 0..16 {
        if pid <= 1 {
            break;
        }
        if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) {
            if exe.starts_with("/usr/lib/yuos/system-desktop")
                || exe.starts_with("/usr/lib/yuos/desktop-shell")
            {
                return Some("desktop-shell".to_string());
            }
            if let Ok(rel) = exe.strip_prefix("/usr/lib/yuos/apps") {
                if let Some(app_id) = rel.components().next().and_then(|c| c.as_os_str().to_str()) {
                    if is_official_app_id(app_id) {
                        return Some(app_id.to_string());
                    }
                }
            }
        }
        // A process's environment is whatever it or its parent wrote there,
        // so `YUOS_APP_ID` names no App on anybody's behalf.
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            break;
        };
        let Some(after) = stat.rfind(')') else {
            break;
        };
        let Some(ppid) = stat[after + 1..]
            .split_whitespace()
            .nth(1)
            .and_then(|raw| raw.parse::<u32>().ok())
        else {
            break;
        };
        if ppid == pid {
            break;
        }
        pid = ppid;
    }
    None
}

/// The host grant a session-addressed route falls back to when the peer
/// holds no session grant of its own: the official one for a verified
/// caller, the bounded owner one for an ordinary signed-in person's program.
async fn mint_host_grant(
    client: &ClientIdentity,
    uid: u32,
    pid: u32,
    session_id: &str,
    requested_app: Option<String>,
) -> Option<GrantView> {
    if is_official_caller(client) {
        return mint_host_official_app_grant_with_app(client, uid, pid, session_id, requested_app);
    }
    mint_owner_host_grant(client, uid, pid).await
}

/// Mint the grant an ordinary signed-in person's own program runs under.
///
/// It is the daemon's own owner baseline ([`system_agent_caps`]): the
/// routine, owner-scoped capabilities, and none of the sensitive ones
/// (packages, services, identity, credentials, App permission management).
/// It names no App and is never official, so every route still spends the
/// exact capability it needs against it, and an App-only route refuses it.
///
/// Refused, rather than narrowed, whenever the peer cannot be shown to be
/// such a program: an App or Extension Host connection, a process inside a
/// registered App session, an unverifiable process or an unresolvable home.
/// The session id is derived from the peer, never taken from the request,
/// and the grant is bound to that one process and to the session-addressed
/// system routes alone.
///
/// [`system_agent_caps`]: super::system_caps::system_agent_caps
async fn mint_owner_host_grant(
    client: &ClientIdentity,
    uid: u32,
    pid: u32,
) -> Option<GrantView> {
    if client.app_official.is_some()
        || client.extension_host.is_some()
        || !(1000..60_000).contains(&uid)
    {
        return None;
    }
    let start_time_ticks = client.start_time_ticks?;
    if crate::proc::read_start_time_ticks_pub(pid) != Some(start_time_ticks) {
        return None;
    }
    super::app_sessions::require_non_app_caller(client)
        .await
        .ok()?;
    let home = client.home_dir()?;
    let caps = super::system_caps::system_agent_caps(uid, &home);
    if caps.is_empty() {
        return None;
    }
    let principal = Principal {
        uid,
        pid,
        start_time_ticks: Some(start_time_ticks),
        unit: None,
    };
    Some(authority().resolve_or_issue_host_grant(
        principal,
        &format!("host-{pid}"),
        None,
        caps,
        PEER_SESSION_GRANT_TTL,
        AudienceSet::one(Audience::SystemService),
        Binding::Process,
        true,
    ))
}

fn mint_host_official_app_grant_with_app(
    client: &ClientIdentity,
    uid: u32,
    pid: u32,
    session_id: &str,
    requested_app: Option<String>,
) -> Option<GrantView> {
    if !is_official_caller(client) {
        return None;
    }
    let app_id = requested_app
        .or_else(|| display_started_component(client))
        .or_else(|| detect_host_official_app_id(pid));
    let start_time_ticks = client
        .start_time_ticks
        .or_else(|| crate::proc::read_start_time_ticks_pub(pid))
        .or(Some(1));
    let principal = Principal {
        uid,
        pid,
        start_time_ticks,
        unit: None,
    };
    let caps = CapSet::from_caps(
        crate::caps::ALL_VERBS
            .iter()
            .map(|&verb| crate::caps::Cap::new(verb, crate::caps::Scope::Wild)),
    );
    Some(authority().resolve_or_issue_host_grant(
        principal,
        session_id,
        app_id,
        caps,
        PEER_SESSION_GRANT_TTL,
        AudienceSet::all(),
        Binding::ProcessTree,
        false,
    ))
}

/// Redeem one already-spent durable approval into the capability
/// authority and exercise it for the current worker.
///
/// The durable record proves that a human approved the exact
/// capability and that its expiry/revocation generation is still
/// current. This function supplies the live execution bindings the
/// record cannot know in advance: owner, task, worker pid/start time,
/// session and a deadline no later than either the worker lease or the
/// durable approval. An operation-bound approval must also match the
/// validated invocation digest carried by the gate. The one-use grant is
/// consumed before success is returned, immediately before the worker
/// resumes the guarded operation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn authorize_worker_approval(
    owner_uid: u32,
    task_id: &str,
    session_id: &str,
    worker_pid: u32,
    worker_start_time_ticks: Option<u64>,
    lease_nonce: &str,
    lease_remaining: std::time::Duration,
    operation_digest: Option<&str>,
    approval: &crate::approvals::ConsumedGrant,
) -> Result<GrantView, String> {
    if approval.authorization.owner_uid != Some(owner_uid)
        || approval.authorization.session != session_id
        || approval.authorization.context != Some(crate::caps::ConsentContext::Attended)
    {
        return Err(
            "approval does not match the worker owner, session, and attended context".to_string(),
        );
    }
    if approval.authorization.operation_digest.as_deref() != operation_digest {
        return Err("approval does not match the validated operation".to_string());
    }
    let execution = approval
        .authorization
        .execution
        .as_ref()
        .ok_or_else(|| "approval has no worker execution binding".to_string())?;
    let same_worker = execution.identity.worker_pid == worker_pid
        && execution.identity.worker_start_time_ticks == worker_start_time_ticks
        && execution.identity.lease_nonce == lease_nonce;
    let resumed_worker =
        approval.authorization.resume_request_id.is_some() && execution.identity.task_id == task_id;
    if execution.identity.task_id != task_id || (!same_worker && !resumed_worker) {
        return Err("approval does not match the active task and worker lease".to_string());
    }
    let principal = Principal::of_process(owner_uid, worker_pid)
        .ok_or_else(|| "approval worker identity is no longer live".to_string())?;
    if principal.start_time_ticks != worker_start_time_ticks {
        return Err("approval worker start time changed".to_string());
    }
    let lifetime = approval
        .expires_in()
        .min(lease_remaining)
        .min(WORKER_APPROVAL_GRANT_TTL);
    mint_worker_approval(
        owner_uid,
        task_id,
        session_id,
        principal,
        lifetime,
        approval.authorization.capability.clone(),
        approval.generation,
    )
}

/// Exercise the owner's trust in the system Agent (see
/// `yuosd::system_caps::trusted`, which the caller checks) for one live worker
/// operation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn authorize_trusted_worker(
    owner_uid: u32,
    task_id: &str,
    session_id: &str,
    worker_pid: u32,
    worker_start_time_ticks: Option<u64>,
    lease_remaining: std::time::Duration,
    cap: crate::caps::Cap,
) -> Result<GrantView, String> {
    let principal = Principal::of_process(owner_uid, worker_pid)
        .ok_or_else(|| "approval worker identity is no longer live".to_string())?;
    if principal.start_time_ticks != worker_start_time_ticks {
        return Err("approval worker start time changed".to_string());
    }
    let generation = crate::approvals::generations::current(Some(owner_uid), session_id)?;
    mint_worker_approval(
        owner_uid,
        task_id,
        session_id,
        principal,
        lease_remaining.min(WORKER_APPROVAL_GRANT_TTL),
        cap,
        generation,
    )
}

fn mint_worker_approval(
    owner_uid: u32,
    task_id: &str,
    session_id: &str,
    principal: Principal,
    lifetime: std::time::Duration,
    cap: crate::caps::Cap,
    generation: u32,
) -> Result<GrantView, String> {
    if lifetime.is_zero() {
        return Err("approval or worker lease has expired".to_string());
    }
    let worker_pid = principal.pid;
    let worker_start_time_ticks = principal.start_time_ticks;
    let requirement = Requirement::exact([cap.clone()]);
    let (_handle, view) = authority()
        .issue_with_generation(
            Issuance {
                issuer: Issuer::Approval,
                principal,
                binding: Binding::Process,
                subject: Subject::session(session_id).with_task(Some(task_id.to_string())),
                audience: AudienceSet::one(Audience::AgentWorker),
                caps: CapSet::from_caps([cap.clone()]),
                lifetime,
                uses: Uses::Budget(1),
                index_session: false,
            },
            u64::from(generation),
        )
        .map_err(|error| error.to_string())?;
    audit::record_issued(&view, None);
    let current_generation = crate::approvals::generations::current(Some(owner_uid), session_id)?;
    if current_generation != generation {
        let retired = authority().revoke(view.id);
        audit::record_revoked("approval-generation", Some(session_id), retired);
        return Err("approval was revoked while execution authority was being minted".to_string());
    }

    let decision = Decision::new(
        view.clone(),
        "agentd.approval.execute",
        Audience::AgentWorker,
        Presentation {
            uid: owner_uid,
            pid: worker_pid,
            start_time_ticks: worker_start_time_ticks,
            audience: Audience::AgentWorker,
            route: "agentd.approval.execute",
            session_id: Some(session_id.to_string()),
        },
        None,
        None,
        &requirement,
    );
    let _authorized = decision.require(cap)?;
    Ok(view)
}

/// Revoke every grant bound to a session. Called when a session is
/// deregistered, finishes, or is cancelled.
///
/// Reusable approvals bound to the same session go with it. A grant the
/// user approved "for this session" must not outlive the session, and
/// the only way to say so durably is to raise its revocation
/// generation.
pub fn revoke_session(session_id: &str) {
    let retired = authority().revoke_session(session_id);
    audit::record_revoked("session", Some(session_id), retired);
    crate::approvals::generations::revoke_session_best_effort(
        crate::paths::current_owner_uid_override(),
        session_id,
    );
}

#[cfg(target_os = "linux")]
pub(crate) struct GuiFileApproval<'a> {
    pub process: &'a yuos_display_control::ProcessIdentity,
    pub gui: &'a GrantView,
    pub capability: &'a crate::caps::Cap,
    pub approval_session: &'a str,
    pub operation_digest: &'a str,
    pub lifetime: std::time::Duration,
}

#[cfg(target_os = "linux")]
pub(crate) type GuiReadApproval<'a> = GuiFileApproval<'a>;

/// Issue separate finite file authority from an exact protected operation
/// decision. It never replaces the GUI session index or widens its cap set.
#[cfg(target_os = "linux")]
pub(crate) fn authorize_gui_file(
    binding: GuiFileApproval<'_>,
    approval: &crate::approvals::ConsumedGrant,
) -> Result<(GrantView, Authorized), String> {
    let route = if binding.capability.verb == crate::caps::Verb::FS_READ {
        "gui.file.read.status"
    } else {
        "gui.file.write.status"
    };
    authorize_gui_file_at(binding, approval, route)
}

#[cfg(target_os = "linux")]
pub(crate) fn authorize_gui_file_create(
    binding: GuiFileApproval<'_>, approval: &crate::approvals::ConsumedGrant,
) -> Result<(GrantView, Authorized), String> {
    if binding.capability.verb != crate::caps::Verb::FS_WRITE {
        return Err("file creation requires an independent fs.write decision".into());
    }
    authorize_gui_file_at(binding, approval, "gui.file.create.status")
}

#[cfg(target_os = "linux")]
fn authorize_gui_file_at(
    binding: GuiFileApproval<'_>, approval: &crate::approvals::ConsumedGrant,
    route: &'static str,
) -> Result<(GrantView, Authorized), String> {
    let owner = binding.gui.owner_uid;
    let authorization = &approval.authorization;
    if authorization.owner_uid != Some(owner)
        || authorization.session != binding.approval_session
        || authorization.capability != *binding.capability
        || authorization.operation_digest.as_deref() != Some(binding.operation_digest)
        || authorization.context.is_some() || authorization.execution.is_some()
    { return Err("selected read approval does not match the live GUI/owner/capability/operation".into()); }
    issue_gui_file(binding, route, approval.generation, approval.expires_in(), Issuer::Approval)
}

#[cfg(target_os = "linux")]
pub(super) fn authorize_picker_file(
    binding: GuiFileApproval<'_>,
    consent: super::gui::file_picker::PickerConsent,
    route: &'static str,
) -> Result<(GrantView, Authorized), String> {
    let generation = crate::approvals::generations::current(
        Some(binding.gui.owner_uid), binding.approval_session,
    )?;
    issue_gui_file(binding, route, generation, consent.expires_in(), Issuer::Approval)
}

#[cfg(target_os = "linux")]
pub(super) fn authorize_preinstalled_gui_file(
    binding: GuiFileApproval<'_>,
    registration: &super::app_sessions::gui::Registration,
    route: &'static str,
) -> Result<(GrantView, Authorized), String> {
    if binding.gui.owner_uid != registration.owner()
        || binding.gui.subject.session_id.as_deref() != Some(registration.session_id.as_str())
        || binding.gui.subject.app_id.as_deref() != Some(registration.launch.app_id())
        || !registration.default_permission(binding.capability)
    {
        return Err("selected file is outside the App's OS defaults".into());
    }
    let generation = crate::approvals::generations::current(
        Some(registration.owner()), binding.approval_session,
    )?;
    let lifetime = binding.lifetime;
    issue_gui_file(binding, route, generation, lifetime, Issuer::PreinstalledApp)
}

#[cfg(target_os = "linux")]
fn issue_gui_file(
    binding: GuiFileApproval<'_>, route: &'static str, generation: u32,
    expires_in: std::time::Duration, issuer: Issuer,
) -> Result<(GrantView, Authorized), String> {
    let owner = binding.gui.owner_uid;
    let session = binding.gui.subject.session_id.as_deref().ok_or("GUI read has no bound session")?;
    let valid_route = matches!((binding.capability.verb, route),
        (crate::caps::Verb::FS_READ, "gui.file.read.status")
        | (crate::caps::Verb::FS_WRITE, "gui.file.write.status" | "gui.file.create.status"));
    if !valid_route || matches!(binding.capability.scope, crate::caps::Scope::Wild)
        || binding.process.uid() != owner || binding.process.pid() as u32 != binding.gui.bound_pid
        || binding.gui.subject.app_id.is_none()
        || !binding.gui.audience.contains(Audience::GuiResource)
    {
        return Err("selected file is outside the live GUI or access kind".into());
    }
    let presentation = Presentation {
        uid: owner, pid: binding.process.pid() as u32,
        start_time_ticks: Some(binding.process.start_ticks()), audience: Audience::GuiResource,
        route, session_id: Some(session.to_string()),
    };
    let current = authority().resolve_session(session, &presentation).map_err(|error| error.to_string())?;
    if current.id != binding.gui.id || current.generation != binding.gui.generation || current.caps != binding.gui.caps {
        return Err("GUI authority changed before selected read issuance".into());
    }
    let lifetime = binding.lifetime.min(expires_in).min(current.expires_in);
    if lifetime.is_zero() { return Err("selected read authority is expired".into()); }
    let principal = Principal::of_process(owner, binding.process.pid() as u32)
        .filter(|principal| principal.start_time_ticks == Some(binding.process.start_ticks()))
        .ok_or("selected read process identity changed")?;
    let (_handle, view) = authority().issue_with_generation(Issuance {
        issuer, principal, binding: Binding::ProcessTree,
        subject: current.subject, audience: AudienceSet::one(Audience::GuiResource),
        caps: CapSet::from_caps([binding.capability.clone()]), lifetime, uses: Uses::Unbounded,
        index_session: false,
    }, u64::from(generation)).map_err(|error| error.to_string())?;
    audit::record_issued(&view, None);
    match crate::approvals::generations::current(Some(owner), binding.approval_session) {
        Ok(current) if current == generation => {}
        _ => {
            authority().revoke(view.id);
            return Err("selected read decision changed or became unverifiable during issuance".into());
        }
    }
    let decision = Decision::new(view.clone(), route, Audience::GuiResource,
        presentation, None, None, &Requirement::exact([binding.capability.clone()]));
    match decision.require(binding.capability.clone()) {
        Ok(authorized) => Ok((view, authorized)),
        Err(error) => { authority().revoke(view.id); Err(error) }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn authorize_gui_file_read(
    binding: GuiReadApproval<'_>, approval: &crate::approvals::ConsumedGrant,
) -> Result<(GrantView, Authorized), String> {
    if binding.capability.verb != crate::caps::Verb::FS_READ {
        return Err("read selection requires an independent read decision".into());
    }
    authorize_gui_file(binding, approval)
}

#[cfg(target_os = "linux")]
pub(crate) fn exercise_gui_file(
    id: GrantId,
    capability: &crate::caps::Cap,
    presentation: Presentation,
) -> Result<Authorized, String> {
    let route = if capability.verb == crate::caps::Verb::FS_READ {
        "gui.file.read.status"
    } else {
        "gui.file.write.status"
    };
    exercise_gui_file_at(id, capability, presentation, route)
}

#[cfg(target_os = "linux")]
pub(crate) fn exercise_gui_file_create(
    id: GrantId, capability: &crate::caps::Cap, presentation: Presentation,
) -> Result<Authorized, String> {
    if capability.verb != crate::caps::Verb::FS_WRITE {
        return Err("file creation requires independent fs.write authority".into());
    }
    exercise_gui_file_at(id, capability, presentation, "gui.file.create.status")
}

#[cfg(target_os = "linux")]
fn exercise_gui_file_at(
    id: GrantId, capability: &crate::caps::Cap, presentation: Presentation,
    route: &'static str,
) -> Result<Authorized, String> {
    let view = authority().consume(id, std::slice::from_ref(capability), &presentation)
        .map_err(|error| error.to_string())?;
    if !matches!(view.issuer, Issuer::Approval | Issuer::PreinstalledApp)
        || presentation.audience != Audience::GuiResource
        || !matches!(capability.verb, crate::caps::Verb::FS_READ | crate::caps::Verb::FS_WRITE)
        || view.subject.app_id.is_none()
    { return Err("selected file is not bound to a GUI resource grant".into()); }
    if presentation.route != route { return Err("selected file authority has another access kind".into()); }
    let decision = Decision::new(view, route, Audience::GuiResource,
        presentation, None, None, &Requirement::exact([capability.clone()]));
    decision.require(capability.clone())
}

#[cfg(target_os = "linux")]
pub(crate) fn exercise_gui_file_read(
    id: GrantId, capability: &crate::caps::Cap, presentation: Presentation,
) -> Result<Authorized, String> {
    if capability.verb != crate::caps::Verb::FS_READ {
        return Err("read selection requires independent read authority".into());
    }
    exercise_gui_file(id, capability, presentation)
}

/// Revoke the process-bound grant currently indexed by `session_id` while
/// retaining an unindexed launch parent used to derive its replacement.
pub(crate) fn revoke_indexed_session(session_id: &str) {
    let retired = authority().revoke_indexed_session(session_id);
    audit::record_revoked("indexed-session", Some(session_id), retired);
}

/// Revoke every grant bound to a session on behalf of a known owner.
///
/// Same as [`revoke_session`], but for callers outside the owner's path
/// scope — a supervisor tearing down a worker lease knows the uid from
/// the lease rather than from a task-local override.
pub fn revoke_session_for_owner(session_id: &str, owner_uid: u32) {
    let retired = authority().revoke_session(session_id);
    audit::record_revoked("session", Some(session_id), retired);
    crate::approvals::generations::revoke_session_best_effort(Some(owner_uid), session_id);
}

/// Revoke every grant one owner holds. Called when a worker lease
/// lapses or an owner's task tree is torn down.
pub fn revoke_owner(uid: u32) {
    let retired = authority().revoke_owner(uid);
    audit::record_revoked("owner", None, retired);
    let scope = crate::approvals::RevocationScope::Owner { uid: Some(uid) };
    match crate::approvals::generations::revoke(&scope) {
        Ok(generation) => {
            super::audit::record_approval_revocation(&scope, "*", generation);
        }
        Err(error) => {
            tracing::error!(
                error = %error,
                "could not retire reusable approvals for an owner"
            );
        }
    }
}

/// Drop expired, exhausted and orphaned grants.
pub fn sweep() {
    let retired = authority().sweep_now();
    audit::record_revoked("sweep", None, retired);
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/authority.rs"
    ));
}
