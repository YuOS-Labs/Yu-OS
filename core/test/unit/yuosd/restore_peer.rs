use super::{Request, requires_root_exchange};
use crate::yuosd::routes::Command;
use serde_json::json;

#[test]
fn observation_restore_requires_authenticated_root_exchange() {
    for command in [
        Command::SystemPackageRestore,
        Command::SystemPackageStatus,
        Command::SystemPackageRecover,
    ] {
        assert!(requires_root_exchange(&Request::build(command, json!({}))));
    }
    let relay = Request::build(
        Command::AppSessionRelay,
        json!({"command":"system.package.restore"}),
    );
    assert!(requires_root_exchange(&relay));
}
