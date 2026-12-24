//! Terminal presentation of OS-owned review requests. No local approval store.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::Stdio;

use yuosd_client::system_review::{
    display_text, format_terminal, AppReviewDecision, PendingReviews, PermissionChoice,
    PermissionSelection, ReviewAction, ReviewDecision, ReviewKind, ReviewStatus, ReviewSubmission,
    SystemReview,
};
use serde_json::{json, Value};

use crate::apps::permission_review::PermissionReview;
use crate::yuosd::routes::Command;
use crate::provenance::runtime::PackageRef;

fn request(command: Command, params: Value) -> Result<Value, String> {
    let response = crate::yuosd::client::request_blocking(
        crate::yuosd::config::socket_path(),
        crate::yuosd::protocol::Request::build(command, params),
    )
    .map_err(|error| format!("system review service is unavailable: {error}"))?;
    if !response.ok {
        let error = response
            .error
            .ok_or("system review response has no error detail")?;
        return Err(crate::errors::error_with_details(
            &error.code,
            &error.message,
            error.data.unwrap_or(Value::Null),
        )
        .to_string());
    }
    response
        .result
        .ok_or_else(|| "system review response has no result".into())
}

fn parse_review(value: Value) -> Result<SystemReview, String> {
    let review: SystemReview = serde_json::from_value(value)
        .map_err(|error| format!("invalid system review response: {error}"))?;
    review.validate().map_err(|error| error.to_string())?;
    let valid_id = [("rv-", 32), ("ap-", 12), ("ph-", 32)].iter().any(|(prefix, length)| {
        review.id.strip_prefix(prefix).is_some_and(|suffix| {
            suffix.len() == *length
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
    });
    if !valid_id || review.revision == 0
        || review.id.starts_with("ph-") != (review.kind == ReviewKind::PhoneApproval)
    {
        return Err("system review response has an invalid request identity or revision".into());
    }
    Ok(review)
}

fn present(review: &SystemReview) -> Result<(), String> {
    let text = format_terminal(review).map_err(|error| error.to_string())?;
    let mut stderr = std::io::stderr().lock();
    writeln!(stderr, "{text}").map_err(|error| format!("display system review: {error}"))?;
    stderr
        .flush()
        .map_err(|error| format!("flush system review: {error}"))
}

/// Prints the open reviews for the Shell, one line whenever they change.
fn watch() -> Result<Option<String>, String> {
    let mut seen = None;
    let mut shown = String::new();
    loop {
        let mut params = json!({"limit":100});
        if let Some(seen) = seen.take() {
            params["seen"] = seen;
        }
        let value = match request(Command::SystemReviewPending, params) {
            Ok(value) => {
                let pending: PendingReviews = serde_json::from_value(value.clone())
                    .map_err(|error| format!("invalid pending reviews: {error}"))?;
                seen = Some(json!(pending
                    .reviews
                    .iter()
                    .map(|review| format!("{}:{}", review.id, review.revision))
                    .collect::<Vec<_>>()));
                value
            }
            // yuosd restarts during an OS update.
            Err(_) => {
                std::thread::sleep(std::time::Duration::from_secs(1));
                json!({"reviews":[]})
            }
        };
        let line = value.to_string();
        if line != shown {
            let mut output = std::io::stdout().lock();
            writeln!(output, "{line}")
                .and_then(|()| output.flush())
                .map_err(|error| format!("write pending reviews: {error}"))?;
            shown = line;
        }
    }
}

pub(crate) fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Decide what a waiting `yu` needs in this terminal, like sudo. Without a
/// terminal, name each request and the command that decides it.
pub(crate) fn decide_or_announce(ids: &[String]) -> Result<(), String> {
    for id in ids {
        if interactive() {
            approve_here(id, PermissionChoice::AllowOnce)?;
        } else {
            eprintln!("Waiting for approval {id}. Approve it in a terminal with: yu review approve {id}");
        }
    }
    Ok(())
}

/// Show one pending request, then authenticate with its fixed helper. A
/// capability request gets `choice`: as with sudo, the password is the
/// confirmation. An App permission is on or off, so it is turned on.
/// Returns false when someone decided the request already.
pub(crate) fn approve_here(id: &str, choice: PermissionChoice) -> Result<bool, String> {
    let review = parse_review(request(Command::SystemReviewShow, json!({"id": id}))?)?;
    if review.status != ReviewStatus::Pending {
        return Ok(false);
    }
    present(&review)?;
    let action = approval_action(&review)?;
    let submission = if action == ReviewAction::ApplyChoices {
        let lasting = review.permissions.iter().all(|permission| {
            permission.supported_choices == [PermissionChoice::Deny, PermissionChoice::AllowForever]
        });
        let choice = if lasting { PermissionChoice::AllowForever } else { choice };
        match choice {
            PermissionChoice::AllowConversation => {
                eprintln!("{}, for every target.", choice.text().english());
            }
            PermissionChoice::AllowForever => eprintln!("{}.", choice.text().english()),
            _ => {}
        }
        choose_all(&review, choice).into()
    } else {
        if !confirm(action)? {
            return Err("system review confirmation was cancelled".into());
        }
        choose_for_app(
            &review,
            ReviewDecision {
                id: review.id.clone(),
                revision: review.revision,
                action,
                choices: Vec::new(),
            },
        )?
    };
    submit(&review, submission).map(|_| true)
}

fn choose_all(review: &SystemReview, choice: PermissionChoice) -> ReviewDecision {
    ReviewDecision {
        id: review.id.clone(),
        revision: review.revision,
        action: ReviewAction::ApplyChoices,
        choices: review
            .permissions
            .iter()
            .map(|permission| PermissionSelection {
                permission_id: permission.id.clone(),
                choice,
            })
            .collect(),
    }
}

/// `SystemReviewDecide` parameters that give a shown capability review `choice`.
pub(crate) fn owner_decision(review: Value, choice: PermissionChoice) -> Result<Value, String> {
    let review = parse_review(review)?;
    Ok(direct_decision(&choose_all(&review, choice).into()))
}

/// Request body for deciding as the owner after this login or terminal
/// authenticated.
fn direct_decision(submission: &ReviewSubmission) -> Value {
    json!({"owner_uid": unsafe { libc::getuid() }, "review": submission})
}

fn read_submission(reader: impl std::io::Read) -> Result<ReviewSubmission, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader
        .take(yuosd_client::system_review::MAX_DECISION_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read system review decision: {error}"))?;
    ReviewSubmission::decode(&bytes).map_err(|error| error.to_string())
}

/// A Yu Agent request needs no password once this login or terminal
/// authenticated.
fn reused_login(review: &SystemReview, submission: &ReviewSubmission) -> Option<SystemReview> {
    if review.kind != ReviewKind::Capability || review.requires_administrator {
        return None;
    }
    request(Command::SystemReviewDecide, direct_decision(submission))
        .and_then(parse_review)
        .ok()
}

/// Root approves without a password when an administrator approved from
/// this terminal session in the last five minutes; otherwise it refuses.
fn reused_administrator(review: &SystemReview, decision: &ReviewDecision) -> bool {
    let once = !decision.choices.is_empty()
        && decision
            .choices
            .iter()
            .all(|selection| selection.choice == PermissionChoice::AllowOnce);
    let reused = review.requires_administrator
        && once
        && request(
            Command::PermissionDecide,
            json!({"id": review.id, "decision": "approve", "duration": "once"}),
        )
        .is_ok();
    if reused {
        eprintln!("Approved with the administrator authentication from this terminal.");
    }
    reused
}

fn confirm(action: ReviewAction) -> Result<bool, String> {
    let mut stderr = std::io::stderr().lock();
    write!(stderr, "{}? [y/N] ", action.text().english())
        .map_err(|error| format!("display system review confirmation: {error}"))?;
    stderr
        .flush()
        .map_err(|error| format!("flush system review confirmation: {error}"))?;
    let mut answer = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|error| format!("read system review confirmation: {error}"))?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn permission_choices(
    review: &SystemReview,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<Vec<PermissionSelection>, String> {
    let mut choices = Vec::new();
    for permission in &review.permissions {
        if permission.supported_choices.is_empty() {
            continue;
        }
        writeln!(
            output,
            "Choose for {} ({}) [empty input cancels]:",
            display_text(&permission.label),
            display_text(&permission.scope.description)
        )
        .map_err(|error| format!("display permission choices: {error}"))?;
        for (index, choice) in permission.supported_choices.iter().enumerate() {
            writeln!(output, "  {}. {}", index + 1, choice.text().english())
                .map_err(|error| format!("display permission choice: {error}"))?;
        }
        output
            .flush()
            .map_err(|error| format!("flush permission choices: {error}"))?;
        let mut answer = String::new();
        input
            .read_line(&mut answer)
            .map_err(|error| format!("read permission choice: {error}"))?;
        let choice = answer
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| permission.supported_choices.get(index))
            .copied()
            .ok_or("no valid permission choice selected; the review remains pending")?;
        choices.push(PermissionSelection {
            permission_id: permission.id.clone(),
            choice,
        });
    }
    Ok(choices)
}

fn approval_action(review: &SystemReview) -> Result<ReviewAction, String> {
    review
        .actions
        .iter()
        .copied()
        .find(|action| *action != ReviewAction::Cancel)
        .ok_or_else(|| "the review has no available confirmation or permission action".into())
}

fn helper_decision(
    decision: &ReviewSubmission,
    review: &SystemReview,
) -> Result<SystemReview, String> {
    let bytes = decision
        .encode_for(review)
        .map_err(|error| error.to_string())?;
    let mut child = std::process::Command::new("/usr/bin/pkexec")
        .arg(review.helper())
        .arg("--system-review-json")
        .stdin(Stdio::piped())
        .stderr(Stdio::inherit())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("launch trusted system review helper: {error}"))?;
    // Polkit authenticates on the controlling terminal; stdin carries only the displayed decision.
    let sent = child
        .stdin
        .take()
        .ok_or("system review helper stdin is unavailable".to_string())
        .and_then(|mut stdin| {
            stdin
                .write_all(&bytes)
                .map_err(|error| format!("send displayed review decision: {error}"))
        });
    let output = child
        .wait_with_output()
        .map_err(|error| format!("wait for system review helper: {error}"))?;
    // pkexec's own exit codes: the password was dismissed or not accepted.
    if matches!(output.status.code(), Some(126 | 127)) {
        return Err(format!(
            "Not approved, because no password was confirmed. Request {} is still waiting.",
            review.id
        ));
    }
    sent?;
    if !output.status.success() {
        return Err(format!(
            "system review authentication was cancelled or failed; inspect request {} before retrying",
            review.id,
        ));
    }
    parse_review(
        serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("invalid system review helper response: {error}"))?,
    )
}

fn decide(review: &SystemReview, decision: &ReviewDecision) -> Result<SystemReview, String> {
    submit(review, decision.clone().into())
}

fn submit(review: &SystemReview, submission: ReviewSubmission) -> Result<SystemReview, String> {
    let decision = submission.decision();
    decision
        .validate_for(review)
        .map_err(|error| error.to_string())?;
    let outcome = if decision.action == ReviewAction::Cancel {
        request(Command::SystemReviewCancel, json!({"review": decision})).and_then(parse_review)
    } else if !interactive() {
        return Err("system review decisions require an interactive OS presentation".into());
    } else if reused_administrator(review, decision) {
        Ok(review.clone())
    } else if let Some(decided) = reused_login(review, &submission) {
        Ok(decided)
    } else {
        helper_decision(&submission, review)
    };
    let refreshed =
        request(Command::SystemReviewShow, json!({"id": review.id})).and_then(parse_review);
    match (outcome, refreshed) {
        (Ok(response), Ok(latest)) => {
            if response.id != review.id || latest.id != review.id {
                return Err("OS decision response does not match the presented review".into());
            }
            Ok(latest)
        }
        (Err(error), Ok(latest)) => {
            present(&latest)?;
            Err(error)
        }
        (result, Err(refresh)) => Err(match result {
            Ok(_) => {
                format!("decision submitted but its current OS state is unavailable: {refresh}")
            }
            Err(error) => format!("{error}; refresh also failed: {refresh}"),
        }),
    }
}

fn choose_for_app(review: &SystemReview, confirmation: ReviewDecision) -> Result<ReviewSubmission, String> {
    let permissions = permission_choices(
        review, &mut std::io::stdin().lock(), &mut std::io::stderr().lock(),
    )?;
    Ok(ReviewSubmission::App(AppReviewDecision { confirmation, permissions }))
}

fn matches_install(review: &SystemReview, expected: &PackageRef, local: &PermissionReview) -> bool {
    matches!(review.kind, ReviewKind::Install | ReviewKind::Update)
        && review.subject.app_id.as_deref() == Some(expected.id.as_str())
        && review.subject.version.as_deref() == Some(local.app_version.as_str())
        && review.subject.publisher == expected.publisher_key_id
        && review.contract_digest.as_deref() == Some(local.contract_digest.as_str())
}

pub(super) fn confirm_install(
    app: &crate::apps::App,
    source: &Path,
    auto_yes: bool,
) -> Result<(PermissionReview, String), String> {
    let expected = PackageRef::of(app.require_verified()?);
    let source = source
        .canonicalize()
        .map_err(|error| format!("resolve system review source: {error}"))?;
    let mut review = parse_review(request(
        Command::SystemReviewPrepare,
        json!({"source": source, "expected_package": expected}),
    )?)?;
    let local = PermissionReview::from_manifest(&app.manifest)?;
    if !matches_install(&review, &expected, &local) {
        return Err("system review does not match the staged App package".into());
    }
    present(&review)?;
    if review.status == ReviewStatus::Pending {
        if auto_yes || !interactive() {
            return Err(crate::errors::error_with_details(
                "approval_required",
                "App installation is waiting for OS permission review; --yes is not a user decision",
                json!({"review_id":review.id, "status":"pending", "hint":"Use the OS review interface or yu review show <id>."}),
            ).to_string());
        }
        let action = approval_action(&review)?;
        if !confirm(action)? {
            decide(
                &review,
                &ReviewDecision {
                    id: review.id.clone(),
                    revision: review.revision,
                    action: ReviewAction::Cancel,
                    choices: Vec::new(),
                },
            )?;
            return Err(
                "App installation was declined; the existing version was not replaced".into(),
            );
        }
        let submission = choose_for_app(&review, ReviewDecision {
            id: review.id.clone(), revision: review.revision, action, choices: Vec::new(),
        })?;
        review = submit(&review, submission)?;
    }
    if review.status != ReviewStatus::Confirmed || !matches_install(&review, &expected, &local) {
        return Err(format!(
            "system review {} is not confirmed for this package; refresh its state",
            review.id
        ));
    }
    Ok((local, review.id))
}

pub(super) fn dispatch(args: &[String]) -> Result<Option<String>, String> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        return crate::cli_help::show_help_for("review");
    }
    if args.iter().any(|arg| arg == "--schema") {
        return match args.first().filter(|arg| !arg.starts_with("--")) {
            Some(command) => crate::cli_help::show_command_schema("review", command),
            None => crate::cli_help::show_builtin_schema("review"),
        };
    }
    let command = args.first().map(String::as_str).unwrap_or("pending");
    if command == "decide" && args.len() == 1 {
        let submission = read_submission(std::io::stdin().lock())?;
        let decided = parse_review(request(Command::SystemReviewDecide, direct_decision(&submission))?)?;
        return Ok(Some(serde_json::to_string(&decided).map_err(|error| {
            format!("encode decided review: {error}")
        })?));
    }
    if command == "pending" && args.len() <= 1 {
        let value = request(Command::SystemReviewPending, json!({"limit":100}))?;
        let pending: PendingReviews = serde_json::from_value(value.clone())
            .map_err(|error| format!("invalid pending reviews: {error}"))?;
        pending.validate().map_err(|error| error.to_string())?;
        for review in pending.reviews {
            present(&review)?;
        }
        return Ok(Some(value.to_string()));
    }
    if command == "watch" && args.len() == 1 {
        return watch();
    }
    let displayed_revision = match (command, args.len()) {
        ("show" | "approve" | "deny", 2) => None,
        ("deny", 3) => Some(
            args[2]
                .parse::<u64>()
                .ok()
                .filter(|revision| *revision != 0)
                .ok_or("invalid displayed review revision")?,
        ),
        _ => {
            return Err(
                "usage: yu review pending | watch | show <id> | approve <id> | deny <id> [revision] | decide < decision.json"
                    .into(),
            );
        }
    };
    let value = request(Command::SystemReviewShow, json!({"id":args[1]}))?;
    let review = parse_review(value.clone())?;
    if displayed_revision
        .is_some_and(|revision| review.id != args[1] || revision != review.revision)
    {
        return Err(
            "the displayed review is stale; inspect its current state before deciding".into(),
        );
    }
    present(&review)?;
    if command == "show" {
        return Ok(Some(value.to_string()));
    }
    let action = if command == "deny" {
        ReviewAction::Cancel
    } else {
        if !interactive() {
            return Err("system review decisions require an interactive OS presentation".into());
        }
        approval_action(&review)?
    };
    let choices = if action == ReviewAction::ApplyChoices {
        permission_choices(
            &review,
            &mut std::io::stdin().lock(),
            &mut std::io::stderr().lock(),
        )?
    } else {
        Vec::new()
    };
    if action != ReviewAction::Cancel && !confirm(action)? {
        return Err("system review confirmation was cancelled".into());
    }
    let decision = ReviewDecision { id: review.id.clone(), revision: review.revision, action, choices };
    let submission = if matches!(action, ReviewAction::ConfirmInstall | ReviewAction::ConfirmActivation | ReviewAction::ConfirmUpdate) {
        choose_for_app(&review, decision)?
    } else {
        decision.into()
    };
    let decided = submit(&review, submission)?;
    Ok(Some(serde_json::to_string(&decided).map_err(|error| {
        format!("encode decided review: {error}")
    })?))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/router/system_review.rs"
    ));
}
