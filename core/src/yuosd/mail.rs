//! Broker route and session/provenance authorization glue for `yuos_mail_bridge`.

use serde_json::{json, Value};
use std::path::Path;

use super::authority::{Audience, Decision, Issuer};
use super::client_identity::{ClientIdentity, FsIdentityGuard};
use super::protocol::BrokerError;
use super::wire::requests::MailExchange;
use crate::caps::{Cap, Scope, Verb};
use crate::extension_host::protocol::HostPurpose;
use crate::provenance::runtime::{self, InstanceClass, PackageRef};
use crate::provenance::{verify, PackageKind, VerifiedPackage};
use yuos_mail_bridge::exchange::{self, ExchangeError, MailRequest};
use yuos_mail_bridge::{MAIL_APP, MAIL_ROOT, PROTOCOL_MARKER};

fn map_error(error: ExchangeError) -> BrokerError {
    match error {
        ExchangeError::Execution(message) => BrokerError::execution(message),
        ExchangeError::Unavailable(message) => BrokerError::unavailable(message),
        ExchangeError::Indeterminate(message) => BrokerError::indeterminate(message),
        ExchangeError::Authorization(message) => BrokerError::authorization(message),
    }
}

// A prefilter for the Root-owned Host lease, not proof of installed provenance.
pub(crate) fn is_mail_package(package: &PackageRef) -> bool {
    exchange::is_mail_identity(
        package.kind == PackageKind::App,
        &package.id,
        package.publisher_key_id.as_deref(),
        package.developer_path.is_some(),
    )
}

pub(crate) fn is_installed_mail_package(root: &Path, package: &PackageRef) -> bool {
    exchange::is_installed_mail_identity(
        root,
        package.kind == PackageKind::App,
        &package.id,
        package.publisher_key_id.as_deref(),
        package.developer_path.is_some(),
    )
}

pub(crate) fn cli_uses_service(app: &crate::apps::App, command: &str) -> bool {
    exchange::mailbox_command(command).is_some()
        && app.require_verified().is_ok_and(|package| {
            is_installed_mail_package(package.dir(), &PackageRef::of(package))
        })
}

pub(super) fn require_service_host(
    client: &ClientIdentity,
    relay: &Decision,
) -> Result<(), BrokerError> {
    relay.require_app(MAIL_APP).map_err(BrokerError::authorization)?;
    if relay.issuer() != Issuer::AppSessionAuthority
        || relay.audience() != Audience::AppRelay
        || client.pid != Some(relay.bound_pid())
        || relay.owner_uid() != client.require_uid().map_err(BrokerError::authorization)?
        || exact_service_host(client).is_none()
    {
        return Err(BrokerError::authorization(
            "Mail requires its authenticated App service Host relay",
        ));
    }
    Ok(())
}

fn exact_service_host(client: &ClientIdentity) -> Option<&str> {
    let host = client.extension_host.as_ref()?;
    let start = host.host_start_time_ticks?;
    let session = host.host_session_id.as_deref()?;
    (host.purpose == HostPurpose::AppService
        && host.owner_uid != 0
        && client.uid == Some(host.owner_uid)
        && client.execution_uid == Some(host.extension_uid)
        && client.pid == Some(host.host_pid)
        && client.start_time_ticks == Some(start)
        && crate::proc::read_start_time_ticks_pub(host.host_pid) == Some(start)
        && host.authority_session_id.as_deref() == Some(session))
        .then_some(session)
}

fn verify_installed(expected: &PackageRef) -> Result<VerifiedPackage, BrokerError> {
    if !is_mail_package(expected) {
        return Err(BrokerError::authorization(
            "Mail requires the official Mail publisher and package",
        ));
    }
    let root = Path::new(MAIL_ROOT);
    crate::provenance::fsec::require_secure_location(root, &[0])
        .map_err(|_| BrokerError::authorization("Mail installation is not at its protected root"))?;
    let trust = crate::provenance::trust_store();
    let package = verify::verify_package(
        root,
        &verify::VerifyOptions::new(PackageKind::App)
            .expect_id(MAIL_APP)
            .signature_only(),
        &trust,
    )
    .map_err(|_| {
        BrokerError::authorization("Mail installation failed signature or tree verification")
    })?;
    if PackageRef::of(&package) != *expected || package.manifest_path() != "app.json" {
        return Err(BrokerError::authorization(
            "Mail is not running the current verified installation",
        ));
    }
    for entry in package.files() {
        let node = crate::provenance::fsec::lstat(&root.join(&entry.path))
            .map_err(|_| BrokerError::authorization("Mail package tree changed"))?;
        if node.uid != 0 || node.is_symlink || node.is_group_or_world_writable() {
            return Err(BrokerError::authorization(
                "Mail package files must be protected by Root",
            ));
        }
    }
    let marker = package
        .read_verified(PROTOCOL_MARKER)
        .map_err(|_| BrokerError::unavailable("Mail requires an updated, signed Mail App package"))?;
    exchange::check_protocol_marker(&marker).map_err(map_error)?;
    Ok(package)
}

fn active_mail_package(
    client: &ClientIdentity,
    authority: &Decision,
    action: &str,
) -> Result<PackageRef, BrokerError> {
    let denied = || BrokerError::authorization("Mail requires a live, bound Mail App call");
    let host_session = exact_service_host(client).ok_or_else(denied)?;
    authority
        .require_app(MAIL_APP)
        .map_err(BrokerError::authorization)?;
    let session = authority.session().map_err(BrokerError::authorization)?;
    if authority.issuer() != Issuer::AppGateway
        || authority
            .app_tool()
            .and_then(|tool| tool.strip_prefix("email."))
            .and_then(exchange::mailbox_command)
            != Some(action)
        || client.uid != Some(authority.owner_uid())
        || authority.session_id() != Some(session.session_id.as_str())
        || session.group.as_deref() != Some("app-mcp")
        || session.app_id.as_deref() != Some(MAIL_APP)
        || session.workdir.as_deref() != Some(MAIL_ROOT)
        || session.parent.as_deref() != Some(host_session)
        || session.pending_bind
        || session.ended_at.is_some()
        || session.pid == client.pid.unwrap_or_default()
        || session.pid != authority.bound_pid()
        || !crate::proc::process_descends_from(session.pid, client.pid.unwrap_or_default())
    {
        return Err(denied());
    }
    let instance = runtime::instance_for(authority.owner_uid(), &session.session_id)
        .map_err(BrokerError::authorization)?
        .ok_or_else(denied)?;
    let process = instance.process.ok_or_else(denied)?;
    if instance.class != InstanceClass::App
        || instance.trust_context_uid != Some(0)
        || process.uid != authority.owner_uid()
        || process.pid != session.pid
        || process.start_time_ticks.is_none()
        || process.start_time_ticks != session.start_time_ticks
        || process.start_time_ticks != crate::proc::read_start_time_ticks_pub(process.pid)
    {
        return Err(denied());
    }
    instance.package.ok_or_else(denied)
}

fn check_current_str(authority: &Decision, package: &VerifiedPackage) -> Result<(), String> {
    authority.ensure_current()?;
    let owner = authority.owner_uid();
    let session = authority
        .session_id()
        .ok_or_else(|| "Mail call lost its session".to_string())?;
    super::trust_withdrawal::check_session(owner, session)?;
    runtime::assert_live_instance_now(owner, session)?;
    package
        .assert_current(&crate::provenance::trust_store())
        .map_err(|_| "Mail installation or publisher trust changed".to_string())
}

fn authorize_attachment(cap: &Cap, authority: &Decision) -> Result<(), BrokerError> {
    if !authority.caps().iter().any(|held| held == cap) {
        return Err(BrokerError::authorization(
            "Mail attachment needs an exact fs.write grant",
        ));
    }
    let _authorized = authority
        .require(cap.clone())
        .map_err(BrokerError::authorization)?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(super) async fn exchange(
    _params: Value,
    _client: &ClientIdentity,
    _authority: &Decision,
) -> Result<Value, BrokerError> {
    Err(BrokerError::unavailable("Mail bridge requires Linux"))
}

#[cfg(target_os = "linux")]
pub(super) async fn exchange(
    params: Value,
    client: &ClientIdentity,
    authority: &Decision,
) -> Result<Value, BrokerError> {
    let wire_request: MailExchange = serde_json::from_value(params)
        .map_err(|error| BrokerError::execution(format!("invalid Mail request: {error}")))?;
    let request = MailRequest {
        action: wire_request.action.as_str().to_string(),
        account: wire_request
            .account
            .as_ref()
            .map(|account| account.as_str().to_string()),
        args: wire_request.args,
        deadline_unix_ms: wire_request.deadline_unix_ms,
    };
    let attachment = exchange::prepare(&request)
        .map_err(BrokerError::execution)?
        .map(|output| Cap::new(Verb::FS_WRITE, Scope::path(&output)));
    let now = exchange::now_ms().map_err(map_error)?;
    let deadline = request.deadline_unix_ms.min(now.saturating_add(55_000));
    if deadline <= now {
        return Err(BrokerError::unavailable(
            "Mail request deadline has expired",
        ));
    }
    if unsafe { libc::geteuid() } != 0 {
        return Err(BrokerError::authorization("Mail requires Root yuosd"));
    }
    let owner = authority.owner_uid();
    let bound = active_mail_package(client, authority, request.action.as_str())?;
    let _admission = super::app_mutation::admit_for_owner(MAIL_APP, owner)
        .map_err(BrokerError::authorization)?;
    let package = tokio::task::spawn_blocking(move || verify_installed(&bound))
        .await
        .map_err(|_| BrokerError::unavailable("Mail package verification did not complete"))??;
    check_current_str(authority, &package).map_err(BrokerError::authorization)?;
    if let Some(cap) = &attachment {
        authorize_attachment(cap, authority)?;
    }
    let mut output = exchange::dispatch(
        &request,
        owner,
        deadline,
        || {
            super::desktop::launch_owner_program(
                client,
                yuos_mail_bridge::THUNDERBIRD_EXECUTABLE,
                yuos_mail_bridge::THUNDERBIRD_SERVICE,
            )
        },
        || authority.ensure_current(),
        || check_current_str(authority, &package),
    )
    .await
    .map_err(map_error)?;
    if let Some(downloaded) = output.attachment {
        let path = {
            let _identity =
                FsIdentityGuard::enter(authority.owner_uid()).map_err(BrokerError::execution)?;
            super::filesystem::resolve_path(&downloaded.output_path)
                .map_err(BrokerError::execution)?
        };
        if path != Path::new(&downloaded.output_path) {
            return Err(BrokerError::execution(
                "Mail attachment output must be canonical",
            ));
        }
        crate::worker::derive::reject_forbidden(&path).map_err(BrokerError::execution)?;
        let target = super::filesystem::Target::open(&path, authority.owner_uid())
            .map_err(BrokerError::execution)?;
        target
            .write_new(&downloaded.bytes, authority)
            .map_err(|error| {
                BrokerError::indeterminate(format!("Mail attachment persistence failed: {error}"))
            })?;
        let object = output.result.as_object_mut().unwrap();
        object.insert("path".into(), json!(downloaded.output_path));
        object.insert("bytes".into(), json!(downloaded.bytes.len()));
        object.insert("sha256".into(), json!(downloaded.sha256));
    }
    Ok(output.result)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/mail.rs"
    ));
}
