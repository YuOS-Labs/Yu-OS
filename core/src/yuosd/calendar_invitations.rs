//! Write-only admission for one invitation in the owner's local calendar.

use serde_json::{Value, json};
use std::sync::Mutex;

use crate::agent::tools::mcp::protocol::CallToolResult;
use crate::approvals::{self, CALENDAR_INVITATION_APPROVAL};
use crate::caps::{AppPermission, Cap, CapSet, Manifest};
use crate::provenance::runtime::{self, InstanceClass, PackageRef};

use super::app_sessions::{installed_app, installed_app_for_session, verify_vendor_app};
use super::authority::{Decision, Issuer};
use super::client_identity::ClientIdentity;
use super::protocol::BrokerError;
use super::state::DaemonState;
use super::wire::requests::{CalendarInvitation, InvitationResponse};

/// Interface verb any App declaring `calendar-invitations` may expose as
/// `<prefix>.invite_respond` to submit invitations.
const SOURCE_VERB: &str = "invite_respond";
const PROVIDER_APP: &str = "calendar";
pub(super) const PROVIDER_TOOL: &str = "calendar.import_invite";
static REVIEW_SUBMISSION: Mutex<()> = Mutex::new(());

pub(super) fn permission() -> Cap {
    AppPermission::CalendarInvitations.representative_cap()
}

pub(crate) fn uses_protected_host(manifest: &Manifest, tool: &str) -> bool {
    is_source(Some(tool))
        && manifest
            .permissions
            .contains(&AppPermission::CalendarInvitations)
}

/// The App's declared invitation tool, when it is an invitation source.
pub(super) fn source_tool(manifest: &Manifest) -> Option<&str> {
    manifest
        .mcp
        .as_ref()?
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .find(|tool| uses_protected_host(manifest, tool))
}

pub(super) fn is_source(tool: Option<&str>) -> bool {
    tool.and_then(|tool| tool.rsplit_once('.'))
        .is_some_and(|(_, verb)| verb == SOURCE_VERB)
}

pub(super) fn is_provider(app: &str, tool: &str) -> bool {
    app == PROVIDER_APP && tool == PROVIDER_TOOL
}

pub(super) fn job_allows_invitation(job: &crate::agent::service::Job, owner: u32) -> bool {
    use crate::session::SessionSource;

    job.owner_uid == Some(owner)
        && job.status == crate::agent::service::JobStatus::Running
        && job.cancel_requested_at.is_none()
        && !job.plan_only
        && job.delegated_from_session_id.is_none()
        && job.activity_work_generation.is_none()
        && job.client.local
        && matches!(
            job.client.source,
            SessionSource::BrokerTask | SessionSource::LocalCli | SessionSource::LocalWeb
        )
}

pub(super) async fn apply(
    state: &DaemonState,
    client: &ClientIdentity,
    authority: &Decision,
    params: Value,
) -> Result<Value, BrokerError> {
    let owner = authority.owner_uid();
    let (Some(source_app), Some(source_tool)) = (authority.app_id(), authority.app_tool()) else {
        return Err(BrokerError::authorization(
            "Calendar invitations require a bound App invitation tool",
        ));
    };
    if owner == 0 || authority.issuer() != Issuer::AppGateway || !is_source(Some(source_tool)) {
        return Err(BrokerError::authorization(
            "Calendar invitations require a bound App invitation tool",
        ));
    }
    let host = client
        .extension_host
        .as_ref()
        .filter(|host| {
            host.purpose == crate::extension_host::protocol::HostPurpose::AppService
                && host.owner_uid == owner
                && client.execution_uid == Some(host.extension_uid)
        })
        .ok_or_else(|| {
            BrokerError::authorization(
                "Calendar invitations require the private App service host",
            )
        })?;
    let cap = permission();
    let _authorized = authority
        .require_bound(cap.clone())
        .map_err(BrokerError::authorization)?;
    let request: CalendarInvitation = serde_json::from_value(params)
        .map_err(|_| BrokerError::execution("Invalid Calendar invitation request"))?;
    let preview = preview(&request).map_err(BrokerError::execution)?;
    if let Some(task) = authority.task_id() {
        let (_, job) = crate::agent::service::Store::open_default()
            .and_then(|store| store.locate_for_owner(task, Some(owner)))
            .map_err(|error| BrokerError::unavailable(error.to_string()))?
            .ok_or_else(|| BrokerError::authorization("The Calendar request has no current Job"))?;
        if !job_allows_invitation(&job, owner) {
            return Err(BrokerError::authorization(
                "Unattended or cancelled Jobs cannot request or apply Calendar invitation changes",
            ));
        }
    }

    let _source_admission = super::app_mutation::admit_for_owner(source_app, owner)
        .map_err(BrokerError::unavailable)?;
    let session = authority.session()?;
    if session.app_id.as_deref() != Some(source_app)
        || session.group.as_deref() != Some("app-mcp")
        || session.pending_bind
        || session.ended_at.is_some()
    {
        return Err(BrokerError::authorization(
            "The App MCP session is not running",
        ));
    }
    let (source, _) = installed_app_for_session(owner, &session.session_id, source_app)
        .map_err(BrokerError::authorization)?;
    if !uses_protected_host(&source.manifest, source_tool) {
        return Err(BrokerError::authorization(
            "The App has not declared the calendar-invitations permission",
        ));
    }
    let trust = crate::provenance::trust_store();
    let source_package = source.require_verified()?;
    runtime::assert_live_instance(owner, &session.session_id, &trust)
        .map_err(BrokerError::authorization)?;
    let process = runtime::instance_for(owner, &session.session_id)
        .map_err(BrokerError::authorization)?
        .filter(|instance| instance.class == InstanceClass::App)
        .and_then(|instance| instance.process)
        .ok_or_else(|| {
            BrokerError::authorization("The App process is not bound to its package")
        })?;
    if process.uid != owner
        || super::app_sessions::process_uid(process.pid) != client.execution_uid
        || !crate::proc::process_descends_from(process.pid, host.host_pid)
        || process.pid != authority.bound_pid()
        || process.pid != session.pid
        || process.start_time_ticks.is_none()
        || process.start_time_ticks != session.start_time_ticks
        || process.start_time_ticks != crate::proc::read_start_time_ticks_pub(process.pid)
    {
        return Err(BrokerError::authorization(
            "The bound App process has changed",
        ));
    }

    let caps = CapSet::from_caps([cap.clone()]);
    crate::approvals::app_policy::require(owner, source_app, &caps)
        .map_err(BrokerError::authorization)?;
    let home = client.require_home_dir()?;
    if crate::approvals::app_policy::InstalledPolicy::from_app(owner, &source, &home)
        .map_err(BrokerError::authorization)?
        .denies(&cap)
    {
        return Err(BrokerError::authorization(
            "Calendar invitation changes are disabled for this App",
        ));
    }
    let target = installed_app(PROVIDER_APP).map_err(BrokerError::unavailable)?;
    verify_vendor_app(target.require_verified()?, &trust).map_err(BrokerError::authorization)?;
    let prepared = super::app_sessions::prepare_calendar_invitation(&target, &request, authority)?;
    let digest = operation_digest(&PackageRef::of(source_package), &prepared.package, &request)?;
    let review_session = format!("{CALENDAR_INVITATION_APPROVAL}{digest}");
    let prompt_session = crate::approvals::app_policy::coarse_prompt_session(
        owner,
        source_app,
        AppPermission::CalendarInvitations,
    );

    use crate::approvals::app_policy::{self, CoarsePermissionState};
    let mut state_now =
        app_policy::effective_coarse_state(owner, source_app, AppPermission::CalendarInvitations)
            .map_err(BrokerError::authorization)?;
    if state_now == CoarsePermissionState::AskOnFirstUse
        && approvals::has_approved_grant_for_owner(&prompt_session, &cap, Some(owner))
            .unwrap_or(false)
    {
        let _ = approvals::consume_app_grant_set_once_for_owner(
            &prompt_session,
            std::slice::from_ref(&cap),
            &[],
            Some(owner),
        );
        let _ = app_policy::set_coarse_permission(
            owner,
            source_app,
            AppPermission::CalendarInvitations,
            true,
        );
        state_now = CoarsePermissionState::Granted;
    }

    let approval_ref = match state_now {
        CoarsePermissionState::Revoked | CoarsePermissionState::SettingsOnlyDisabled => {
            return Err(BrokerError::authorization(
                "Calendar invitation changes are disabled for this App. Enable it in Settings › Privacy & Security.",
            ));
        }
        CoarsePermissionState::Granted => {
            let _ = approvals::consume_app_grant_set_once_for_owner(
                &prompt_session,
                std::slice::from_ref(&cap),
                &[],
                Some(owner),
            );
            "tcc_granted".to_string()
        }
        CoarsePermissionState::AskOnFirstUse => {
            if let Some(approval_id) = request.approval_id.as_ref().map(|id| id.as_str()) {
                if approvals::lookup_pending(approval_id).is_some_and(|pending| {
                    pending.owner_uid == Some(owner)
                        && (pending.session == prompt_session
                            || (pending.session == review_session
                                && pending.operation_digest.as_deref() == Some(&digest)
                                && approvals::is_calendar_invitation_approval(&pending)
                                && approvals::calendar_invitation_review_is_live(&pending)))
                }) {
                    return Ok(json!({"status": "approval_required", "approval_id": approval_id}));
                }
                let evidence = approvals::redeem_exact_operation(
                    approval_id,
                    &review_session,
                    &cap,
                    owner,
                    &digest,
                )
                .map_err(BrokerError::authorization)?
                .ok_or_else(|| {
                    BrokerError::authorization(
                        "Calendar invitation permission was not granted for this App",
                    )
                })?;
                evidence.reference
            } else {
                let _admission = REVIEW_SUBMISSION.lock().map_err(|_| {
                    BrokerError::unavailable("Calendar invitation review is unavailable")
                })?;
                let existing = approvals::list_pending_for_owner(Some(owner))
                    .into_iter()
                    .find(|pending| {
                        pending.session == prompt_session
                            && pending.verb == cap.verb.as_str()
                            && pending.scope == cap.scope
                    });
                let id = match existing {
                    Some(pending) => pending.id,
                    None => approvals::submit_owned(
                        cap.verb,
                        cap.scope,
                        &prompt_session,
                        crate::i18n::tr(
                            "Add and update calendar invitations without reading existing events or sending replies.",
                            "添加和更新日历邀请，不读取现有日程，也不发送回复。",
                        ),
                        Some(format!("{source_app} · Calendar")),
                        Some(owner),
                    )
                    .map_err(BrokerError::unavailable)?,
                };
                return Ok(json!({"status": "approval_required", "approval_id": id}));
            }
        }
    };

    let manager = state
        .app_service_manager()
        .ok_or_else(|| BrokerError::unavailable("Calendar's App service is unavailable"))?;
    crate::provenance::audit(
        "calendar.invitation_admitted",
        json!({
            "owner_uid": owner,
            "app_id": source_app,
            "tool": source_tool,
            "target_app": PROVIDER_APP,
            "target_tool": PROVIDER_TOOL,
            "approval_id": request.approval_id,
            "approval_ref": approval_ref,
            "uid": preview.uid,
            "action": preview.action(),
        }),
    );
    let result = manager.call(prepared).await.map_err(|error| {
        tracing::warn!(
            approval_id = ?request.approval_id.as_ref().map(|t| t.as_str()),
            kind = ?error.kind,
            "approved Calendar invitation dispatch failed"
        );
        BrokerError::indeterminate(
            "Calendar did not confirm the write; check the local calendar before requesting another change",
        )
    })?;
    project_result(&preview, result)
}

fn operation_digest(
    source: &PackageRef,
    target: &PackageRef,
    request: &CalendarInvitation,
) -> Result<String, BrokerError> {
    let bytes = serde_json::to_vec(&(
        "calendar.invitation.v1",
        source,
        target,
        &request.ics,
        &request.source_mailbox,
        &request.organizer,
        request.response,
    ))
    .map_err(|error| {
        BrokerError::execution(format!("Encode Calendar invitation binding: {error}"))
    })?;
    Ok(crate::crypto::sha256_hex(&bytes))
}

#[derive(Debug)]
struct Preview {
    uid: String,
    #[cfg_attr(not(test), allow(dead_code))]
    times: Option<(chrono::NaiveDateTime, chrono::NaiveDateTime)>,
    response: Option<InvitationResponse>,
}

impl Preview {
    fn action(&self) -> &'static str {
        match self.response {
            Some(InvitationResponse::Accept) => "accepted",
            Some(InvitationResponse::Tentative) => "tentative",
            Some(InvitationResponse::Decline) => "declined",
            None => "cancelled",
        }
    }

    #[cfg(test)]
    fn reason(&self, request: &CalendarInvitation) -> String {
        let action = match self.response {
            Some(InvitationResponse::Accept) => "Add accepted invitation to Calendar",
            Some(InvitationResponse::Tentative) => "Add tentative invitation to Calendar",
            Some(InvitationResponse::Decline) => "Decline invitation in Calendar",
            None => "Remove cancelled invitation from Calendar",
        };
        let times = self.times.map_or_else(String::new, |(start, end)| {
            if start.date() == end.date() {
                format!(
                    "\n{} · {} – {} UTC",
                    start.format("%Y-%m-%d"),
                    start.format("%H:%M"),
                    end.format("%H:%M")
                )
            } else {
                format!(
                    "\n{} – {} UTC",
                    start.format("%Y-%m-%d %H:%M"),
                    end.format("%Y-%m-%d %H:%M")
                )
            }
        });
        format!(
            "{action}\nOrganizer: {}\nMailbox: {}{times}",
            request.organizer.as_str(),
            request.source_mailbox.as_str(),
        )
    }
}

fn mailbox(value: &str) -> Option<String> {
    let (local, domain) = value.split_once('@')?;
    if local.is_empty()
        || !local
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".!$&'*+-/=_~".contains(&c))
        || !domain.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    Some(format!("{local}@{}", domain.to_ascii_lowercase()))
}

fn mailto(value: &str) -> Option<String> {
    value
        .get(..7)?
        .eq_ignore_ascii_case("mailto:")
        .then_some(())?;
    mailbox(&value[7..])
}

/// Read only the fields displayed in the protected review. Calendar still
/// validates the complete iCalendar document and enforces revision/UID rules.
fn preview(request: &CalendarInvitation) -> Result<Preview, &'static str> {
    let invalid = "Expected one local iCalendar invitation for this mailbox and organizer";
    let source = mailbox(request.source_mailbox.as_str()).ok_or(invalid)?;
    let organizer = mailbox(request.organizer.as_str()).ok_or(invalid)?;
    let text = request.ics.as_str().replace("\r\n", "\n");
    if text.contains('\r') {
        return Err(invalid);
    }
    let text = text.replace("\n ", "").replace("\n\t", "");
    let lines: Vec<_> = text
        .strip_suffix('\n')
        .unwrap_or(&text)
        .split('\n')
        .collect();
    let begin = lines
        .iter()
        .position(|line| line.eq_ignore_ascii_case("BEGIN:VEVENT"))
        .ok_or(invalid)?;
    if begin == 0
        || lines.len() < begin + 3
        || !lines[0].eq_ignore_ascii_case("BEGIN:VCALENDAR")
        || !lines[lines.len() - 2].eq_ignore_ascii_case("END:VEVENT")
        || !lines[lines.len() - 1].eq_ignore_ascii_case("END:VCALENDAR")
    {
        return Err(invalid);
    }
    let header = &lines[1..begin];
    let event = &lines[begin + 1..lines.len() - 2];
    if header.iter().chain(event.iter()).any(|line| {
        matches!(
            line.split([':', ';'])
                .next()
                .map(str::to_ascii_uppercase)
                .as_deref(),
            Some("BEGIN" | "END" | "RRULE" | "RDATE" | "EXRULE" | "EXDATE" | "RECURRENCE-ID")
        )
    }) {
        return Err(invalid);
    }
    if property(header, "VERSION", false)? != "2.0" {
        return Err(invalid);
    }
    let uid = property(event, "UID", false)?;
    if uid.is_empty() || uid.len() > 255 || !uid.bytes().all(|c| c.is_ascii_graphic() && c != b'\\')
    {
        return Err(invalid);
    }
    if mailto(property(event, "ORGANIZER", true)?).as_ref() != Some(&organizer) {
        return Err(invalid);
    }
    let method = property(header, "METHOD", false)?;
    let times = match request.response {
        None if method.eq_ignore_ascii_case("CANCEL") => None,
        Some(_) if method.eq_ignore_ascii_case("REQUEST") => {
            if !event
                .iter()
                .filter_map(|line| property_value(line, "ATTENDEE", true))
                .any(|value| mailto(value).as_ref() == Some(&source))
            {
                return Err(invalid);
            }
            let parse_time = |key| {
                let raw = property(event, key, true)?;
                if raw.len() != 16 {
                    return Err(invalid);
                }
                chrono::NaiveDateTime::parse_from_str(raw, "%Y%m%dT%H%M%SZ").map_err(|_| invalid)
            };
            let (start, end) = (parse_time("DTSTART")?, parse_time("DTEND")?);
            if start >= end {
                return Err(invalid);
            }
            Some((start, end))
        }
        _ => return Err("Invitation response must match iCalendar REQUEST or CANCEL"),
    };
    Ok(Preview {
        uid: uid.to_owned(),
        times,
        response: request.response,
    })
}

fn property<'a>(lines: &[&'a str], key: &str, parameters: bool) -> Result<&'a str, &'static str> {
    let mut matched = lines
        .iter()
        .filter_map(|line| property_value(line, key, parameters));
    match (matched.next(), matched.next()) {
        (Some(value), None) => Ok(value),
        _ => Err("Invalid or ambiguous iCalendar invitation property"),
    }
}

fn property_value<'a>(line: &'a str, key: &str, parameters: bool) -> Option<&'a str> {
    let mut quoted = false;
    let colon = line.find(|char| {
        if char == '"' {
            quoted = !quoted;
        }
        char == ':' && !quoted
    })?;
    let name = &line[..colon];
    (name.eq_ignore_ascii_case(key)
        || parameters
            && name
                .split_once(';')
                .is_some_and(|(name, _)| name.eq_ignore_ascii_case(key)))
    .then_some(&line[colon + 1..])
}

fn project_result(preview: &Preview, result: CallToolResult) -> Result<Value, BrokerError> {
    if result.is_error == Some(true) {
        return Err(BrokerError::execution(
            "Calendar rejected the approved invitation change",
        ));
    }
    let result = result
        .structured_content
        .as_ref()
        .ok_or_else(missing_receipt)?;
    let event_id = result
        .get("event_id")
        .and_then(Value::as_str)
        .filter(|id| {
            id.strip_prefix("evt-invite-").is_some_and(|suffix| {
                suffix.len() == 32 && suffix.bytes().all(|c| c.is_ascii_hexdigit())
            })
        })
        .ok_or_else(missing_receipt)?;
    if result.get("status").and_then(Value::as_str) != Some(preview.action()) {
        return Err(missing_receipt());
    }
    Ok(json!({"status": "applied", "event_id": event_id, "response": preview.action()}))
}

fn missing_receipt() -> BrokerError {
    BrokerError::indeterminate(
        "Calendar returned no matching invitation receipt; check the local calendar",
    )
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/calendar_invitations.rs"
    ));
}
