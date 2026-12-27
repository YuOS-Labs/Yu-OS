use chrono::Utc;
use serde_json::{json, Value};
use std::str::FromStr;

use crate::caps::Role;
use crate::session::{
    self, Mutation, RollbackOutcome, SessionId, SessionOrigin, Status as SessionStatus,
};

use super::client_identity::ClientIdentity;
use super::protocol::BrokerError;
use super::state::{DaemonState, TransactionHandle};

pub fn begin(
    state: &DaemonState,
    params: Value,
    client: &ClientIdentity,
) -> Result<Value, BrokerError> {
    let owner_uid = client.require_uid().map_err(BrokerError::execution)?;
    // Canonical, ownership-checked home — the same derivation the
    // capability baseline and the execution-time clamp use.
    let owner_home =
        super::system_caps::verified_owner_home(owner_uid).map_err(BrokerError::execution)?;
    let purpose = required_string(&params, "purpose").map_err(BrokerError::execution)?;
    let session_id =
        session::create(&purpose).map_err(|error| BrokerError::execution(error.to_string()))?;
    if let Err(error) = session::update_meta(&session_id, |meta| {
        meta.creator_runtime = Some("yuosd-transaction-pending".to_string());
        meta.role = Some(Role::Observer);
        meta.owner_uid = Some(owner_uid);
        meta.origin = Some(SessionOrigin::SystemAgentTask);
        meta.client = crate::session::SessionClient::new(
            crate::session::SessionSource::BrokerTask,
            client.attended_local,
            true,
        );
        meta.status = SessionStatus::Running;
    }) {
        return Err(BrokerError::execution(fail_new_session(
            &session_id,
            "initialize transaction metadata",
            error.to_string(),
        )));
    }
    let caps = super::system_caps::system_agent_caps(owner_uid, &owner_home);
    if let Err(error) = session::set_caps(&session_id, &caps) {
        return Err(BrokerError::execution(fail_new_session(
            &session_id,
            "set transaction capabilities",
            error.to_string(),
        )));
    }

    let lease = match session::try_acquire(&session_id) {
        Ok(lease) => lease,
        Err(error) => {
            return Err(BrokerError::execution(fail_new_session(
                &session_id,
                "acquire transaction lease",
                error.to_string(),
            )));
        }
    };
    if let Err(error) = session::update_meta(&session_id, |meta| {
        meta.creator_runtime = Some("yuosd-transaction".to_string());
        meta.status = SessionStatus::Running;
    }) {
        drop(lease);
        let cleanup = session::end(&session_id, SessionStatus::Failed);
        return Err(BrokerError::execution(match cleanup {
            Ok(()) => format!("activate transaction metadata: {error}"),
            Err(cleanup) => {
                format!("activate transaction metadata: {error}; marking session failed: {cleanup}")
            }
        }));
    }
    let handle = TransactionHandle {
        session_id: session_id.clone(),
        purpose: purpose.clone(),
        started_at: Utc::now(),
        owner_uid,
        lease,
    };
    if let Err(error) = state.insert_transaction(handle) {
        let cleanup = session::end(&session_id, SessionStatus::Failed);
        let mut broker = BrokerError::from(error);
        if let Err(cleanup) = cleanup {
            broker.message = format!(
                "{}; marking orphaned transaction session failed: {cleanup}",
                broker.message
            );
        }
        return Err(broker);
    }

    Ok(json!({
        "id": session_id.as_str(),
        "purpose": purpose,
        "status": "running",
        "owner_uid": owner_uid,
    }))
}

pub fn list(state: &DaemonState, client: &ClientIdentity) -> Result<Value, BrokerError> {
    let transactions = state
        .list_transactions_for_owner(owner_filter(client)?)?
        .into_iter()
        .map(|tx| {
            json!({
                "id": tx.id,
                "purpose": tx.purpose,
                "started_at": tx.started_at,
                "status": "running",
                "owner_uid": tx.owner_uid,
            })
        })
        .collect::<Vec<_>>();

    Ok(json!({ "transactions": transactions }))
}

pub fn commit(
    state: &DaemonState,
    params: Value,
    client: &ClientIdentity,
) -> Result<Value, BrokerError> {
    let id = required_string(&params, "id").map_err(BrokerError::execution)?;
    let session_id = parse_session_id(&id).map_err(BrokerError::execution)?;
    let handle = state
        .take_transaction_for_owner(session_id.as_str(), owner_filter(client)?)?
        .ok_or_else(|| {
            BrokerError::execution(format!(
                "transaction is not active: {}",
                session_id.as_str()
            ))
        })?;

    if let Err(error) = session::end(&handle.session_id, SessionStatus::Done) {
        return Err(restore_handle_after_error(
            state,
            handle,
            "commit",
            error.to_string(),
        ));
    }
    drop(handle);

    Ok(json!({
        "id": session_id.as_str(),
        "status": "committed",
    }))
}

pub async fn rollback(
    state: &DaemonState,
    params: Value,
    client: &ClientIdentity,
) -> Result<Value, BrokerError> {
    let id = required_string(&params, "id").map_err(BrokerError::execution)?;
    let session_id = parse_session_id(&id).map_err(BrokerError::execution)?;
    let owner_uid = owner_filter(client)?;
    state.require_transaction_owner(session_id.as_str(), owner_uid)?;
    // Undoing a change for everyone is one, too.
    if session::iter_mutations(&session_id)
        .map_err(|error| BrokerError::execution(error.to_string()))?
        .iter()
        .any(|record| {
            matches!(
                record.mutation,
                Mutation::SystemPackage { .. } | Mutation::SystemService { .. }
            )
        })
    {
        let owner = client.require_uid().map_err(BrokerError::execution)?;
        super::administrator::authorize(owner, super::administrator::Change::Software)
            .await
            .map_err(BrokerError::authorization)?;
    }
    let session_info = super::session_scope::trusted_session_info(&session_id, "yuosd-rollback")
        .map_err(|error| {
            BrokerError::execution(format!("transaction rollback session scope: {error}"))
        })?;
    let package_authority = super::packages::rollback_authority(client).await;
    crate::proc::with_trusted_session_override(session_info, async {
        rollback_scoped(
            state,
            session_id,
            owner_uid,
            client,
            package_authority.as_ref(),
        )
    })
    .await
}

fn rollback_scoped(
    state: &DaemonState,
    session_id: SessionId,
    owner_uid: Option<u32>,
    client: &ClientIdentity,
    package_authority: Result<&super::authority::Decision, &String>,
) -> Result<Value, BrokerError> {
    let handle = state
        .take_transaction_for_owner(session_id.as_str(), owner_uid)?
        .ok_or_else(|| {
            BrokerError::execution(format!(
                "transaction is not active: {}",
                session_id.as_str()
            ))
        })?;
    // Set only by Root's typed refusal of an inverse, never by an error's text.
    let component_check_busy = std::cell::Cell::new(false);
    let mut restore = |session: &SessionId, seq, package: &str, version: Option<&str>, held| {
        let authority = package_authority.map_err(|error| error.clone())?;
        super::packages::restore_in_process(
            state, client, authority, session, seq, package, version, held,
        )
        .inspect_err(|error| {
            if matches!(error, session::PackageRestoreError::ComponentCheckBusy) {
                component_check_busy.set(true);
            }
        })
    };
    let mut completion = |session: &SessionId, seq, package: &str, version: Option<&str>, held| {
        super::packages::inverse_completion_in_process(client, session, seq, package, version, held)
    };
    let rolled_back =
        match session::rollback_with_package_restore(&session_id, &mut restore, &mut completion) {
            Ok(rolled_back) => rolled_back,
            Err(error) => {
                return Err(restore_handle_after_error(
                    state,
                    handle,
                    "rollback",
                    error.to_string(),
                ));
            }
        };
    if rolled_back
        .iter()
        .any(|entry| entry.status == crate::session::RollbackStatus::Pending)
    {
        state.insert_transaction(handle)?;
        return Ok(json!({
            "id": session_id.as_str(),
            "status": "accepted",
            "accepted": true,
            "completion": "query_package_transactions",
            "entries": rolled_back.into_iter().map(entry_value).collect::<Vec<_>>(),
        }));
    }
    let incomplete = rolled_back
        .iter()
        .filter(|entry| {
            matches!(
                entry.status,
                crate::session::RollbackStatus::Failed
                    | crate::session::RollbackStatus::Skipped
                    | crate::session::RollbackStatus::Pending
            )
        })
        .map(|entry| format!("{}#{}: {}", entry.verb, entry.seq, entry.detail))
        .collect::<Vec<_>>();
    if !incomplete.is_empty() && component_check_busy.get() {
        // The pass ended at an inverse Root never dispatched. Entries undone before it stay
        // recorded as undone, and the transaction stays open as after any failed pass.
        let restored = state
            .insert_transaction(handle)
            .map_err(BrokerError::from);
        return Err(finish_busy_rollback(&rolled_back, restored));
    }
    if !incomplete.is_empty() {
        return Err(restore_handle_after_error(
            state,
            handle,
            "rollback",
            format!("incomplete entries: {}", incomplete.join("; ")),
        ));
    }
    let entries = rolled_back.into_iter().map(entry_value).collect::<Vec<_>>();

    if let Err(error) = session::end(&handle.session_id, SessionStatus::Failed) {
        return Err(restore_handle_after_error(
            state,
            handle,
            "finish rollback",
            error.to_string(),
        ));
    }
    drop(handle);

    Ok(json!({
        "id": session_id.as_str(),
        "status": "rolled_back",
        "entries": entries,
    }))
}

fn fail_new_session(session_id: &SessionId, stage: &str, error: String) -> String {
    match session::end(session_id, SessionStatus::Failed) {
        Ok(()) => format!("{stage}: {error}"),
        Err(cleanup) => format!("{stage}: {error}; marking session failed: {cleanup}"),
    }
}

/// The reply for a pass that Root's typed refusal ended. Call it only with that evidence.
///
/// The messages are fixed: an entry's detail can quote a package, a path or a provider
/// error. Only a pass whose single unfinished entry is that package inverse may be
/// requested again as it is; entries undone before it stay undone.
fn rollback_busy_error(entries: &[RollbackOutcome]) -> BrokerError {
    use crate::session::RollbackStatus::{AlreadyDone, Failed, Restored};

    let unfinished = entries
        .iter()
        .filter(|entry| !matches!(entry.status, Restored | AlreadyDone))
        .collect::<Vec<_>>();
    if let [entry] = unfinished.as_slice() {
        if entry.status == Failed && entry.verb == "sys.package" {
            return BrokerError::unavailable(
                "The system components are being checked, so one package change was not \
                 undone and its inverse was not sent. Request the rollback again shortly",
            );
        }
    }
    BrokerError::execution(
        "Transaction rollback is incomplete: one package inverse was not sent while the \
         system components were being checked, and other entries were not undone. \
         Inspect the transaction before another rollback",
    )
}

/// The final reply for a pass that Root's typed refusal ended, given the result of putting
/// the transaction handle back, which the caller does exactly once.
///
/// Only a restored handle allows the reply that may suggest another rollback. Otherwise
/// the transaction's state is unconfirmed: the reply keeps the kind and audit class of
/// the restoring error, replaces its message with fixed text, drops its data and suggests
/// no retry.
fn finish_busy_rollback(
    entries: &[RollbackOutcome],
    restored: Result<(), BrokerError>,
) -> BrokerError {
    match restored {
        Ok(()) => rollback_busy_error(entries),
        Err(mut error) => {
            error.message = "Transaction rollback is incomplete. The transaction handle could \
                             not be restored. Check the transaction status before taking \
                             further action."
                .into();
            error.data = None;
            error
        }
    }
}

fn restore_handle_after_error(
    state: &DaemonState,
    handle: TransactionHandle,
    operation: &str,
    error: String,
) -> BrokerError {
    match state.insert_transaction(handle) {
        Ok(()) => BrokerError::execution(format!("transaction {operation} failed: {error}")),
        Err(restore) => {
            let mut broker = BrokerError::from(restore);
            broker.message = format!(
                "transaction {operation} failed: {error}; restoring handle failed: {}",
                broker.message
            );
            broker
        }
    }
}

fn owner_filter(client: &ClientIdentity) -> Result<Option<u32>, BrokerError> {
    let uid = client.require_uid().map_err(BrokerError::execution)?;
    Ok((uid != 0).then_some(uid))
}

fn entry_value(entry: RollbackOutcome) -> Value {
    serde_json::to_value(entry).unwrap_or_else(|err| {
        json!({
            "kind": "serialization_error",
            "error": err.to_string(),
        })
    })
}

fn parse_session_id(raw: &str) -> Result<SessionId, String> {
    SessionId::from_str(raw).map_err(|err| err.to_string())
}

fn required_string(params: &Value, key: &str) -> Result<String, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("missing required string parameter: {key}"))
}

#[cfg(test)]
mod rollback_busy_tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/rollback_busy.rs"
    ));
}
