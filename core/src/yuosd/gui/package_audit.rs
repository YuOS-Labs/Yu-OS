use std::future::Future;
use std::time::Instant;

use serde_json::Value;

use crate::audit_policy;
use crate::yuosd::client_identity::ClientIdentity;
use crate::yuosd::protocol::{BrokerError, Response};
use crate::yuosd::routes::Command;
use crate::yuosd::wire::RequestId;
use crate::yuosd::{audit, system_journal};

pub(super) async fn recorded<F>(
    id: RequestId,
    params: Value,
    client: &ClientIdentity,
    handle: impl FnOnce(Value) -> F,
) -> Response
where
    F: Future<Output = Result<Value, BrokerError>>,
{
    let route = Command::GuiPackageIntent.route();
    let facts = audit_policy::request_facts_for_route(route.name, route.audit_fields, &params);
    let started = Instant::now();
    let response = match handle(params).await {
        Ok(value) => Response::ok(id, value),
        Err(error) => Response::handler_error(id, error),
    };
    let outcome = response.audit_facts();
    let elapsed = started.elapsed();
    if let Err(error) = audit::record_request(&facts, &outcome, elapsed, client) {
        tracing::error!(%error, "failed to write yuosd audit record");
    }
    system_journal::record_yuosd_request(&facts, &outcome, elapsed, client);
    response
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/gui/package_audit.rs"
    ));
}
