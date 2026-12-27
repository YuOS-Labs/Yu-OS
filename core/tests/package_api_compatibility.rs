//! Compile the original package entry points as an external consumer.
//! These functions are type-checked only. No package operation is dispatched.

use serde_json::Value;
use yu::session::SessionId;
use yu::yuosd::{
    authority::Decision, client_identity::ClientIdentity, packages, state::DaemonState,
};

#[allow(dead_code)]
async fn package_calls(
    state: &DaemonState,
    params: Value,
    client: &ClientIdentity,
    authority: &Decision,
) {
    let _: Result<Value, String> =
        packages::install(state, params.clone(), client, authority).await;
    let _: Result<Value, String> =
        packages::control(state, params.clone(), client, authority).await;
    let _: Result<Value, String> = packages::restore(state, params, client, authority).await;
}

#[test]
fn legacy_package_inverse_signature() {
    let _: fn(&SessionId, u64, &str, Option<&str>, bool) -> Result<Value, String> =
        packages::restore_package_state;
}
