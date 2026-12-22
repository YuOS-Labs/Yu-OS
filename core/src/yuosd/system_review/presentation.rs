//! Projection into the one OS terminal/desktop review contract.

use crate::approvals::{
    self,
    presentation::LegacyReview,
    system_review::{permission_choices, ReviewRecord},
    GrantDuration,
};
use crate::caps::{catalog, Risk, Verb};
use crate::provenance::runtime::PackageRef;
use yuosd_client::system_review::{
    PendingReviews, PermissionChoice, PermissionUse, ReviewAction, ReviewDetail, ReviewKind,
    ReviewPermission, ReviewRisk, ReviewScope, ReviewStatus, ReviewSubject, ScopeKind,
    SystemReview,
};

fn risk(value: Risk) -> ReviewRisk {
    match value {
        Risk::Low => ReviewRisk::Low,
        Risk::Medium => ReviewRisk::Medium,
        Risk::High => ReviewRisk::High,
        Risk::Critical => ReviewRisk::Critical,
    }
}

pub(in crate::yuosd) fn stamped(
    owner: u32,
    mut review: SystemReview,
) -> Result<SystemReview, String> {
    review.validate().map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(&review)
        .map_err(|error| format!("encode system review projection: {error}"))?;
    review.revision =
        approvals::presentation::revision(owner, &review.id, &crate::crypto::sha256_hex(&bytes))?;
    Ok(review)
}

pub(super) fn app(record: &ReviewRecord) -> Result<SystemReview, String> {
    use crate::approvals::system_review::{ReviewKind as StoredKind, ReviewState};

    let disclosure = record.resolved_permissions()?;
    let previous = permission_choices(record.owner_uid, &record.package)?;
    use crate::provenance::TrustTier;
    let tier = [
        TrustTier::Vendor,
        TrustTier::System,
        TrustTier::User,
        TrustTier::Developer,
    ]
    .into_iter()
    .find(|tier| tier.as_str() == record.package.tier)
    .ok_or("unknown App review trust tier")?;
    let ceiling = crate::provenance::Ceiling::for_package(tier, false, &record.package.id);
    let status = match record.effective_state()? {
        ReviewState::Pending => ReviewStatus::Pending,
        ReviewState::Approved => ReviewStatus::Confirmed,
        ReviewState::Consumed => ReviewStatus::Consumed,
        ReviewState::Denied => ReviewStatus::Cancelled,
        ReviewState::Expired => ReviewStatus::Expired,
        ReviewState::Stale => ReviewStatus::Stale,
    };
    let kind = match record.kind {
        StoredKind::AppInstall => ReviewKind::Install,
        StoredKind::AppActivation => ReviewKind::Activation,
    };
    let permissions = disclosure.permissions.iter().map(|permission| {
        let ai_choice = record.ai_choice(permission, &ceiling)?;
        let id = match &ai_choice {
            Some((id, _)) => id.clone(),
            None => permission.decision_id()?,
        };
        // A third-party App's system permission is never a saved choice: an
        // administrator approves its use.
        let administrator = ceiling.requires_administrator(&crate::caps::Cap::new(
            permission.verb,
            permission.scope.clone(),
        ));
        let current = record.permission_choices.get(&id).or_else(|| {
            ai_choice.is_none().then(|| previous.get(&id)).flatten()
        }).filter(|_| !administrator).map(|choice| {
            if *choice && !record.is_revoked_ai_choice(&id) { PermissionChoice::AllowAlways } else { PermissionChoice::Deny }
        });
        let selectable = status == ReviewStatus::Pending && current.is_none()
            && (ai_choice.is_some() || (record.can_choose_permissions()
                && permission.persistent_cap(&ceiling).is_some()));
        Ok(ReviewPermission {
            id,
            verb: permission.verb.as_str().to_string(),
            label: permission.label.clone(),
            blurb: if permission.requests_install_ai() {
                "Optional. Allows this App's declared AI policy for this model after installation. The App may send text to the provider shown. Leaving AI off does not block the App.".into()
            } else {
                permission.description.clone()
            },
            risk: risk(permission.risk),
            scope: ReviewScope {
                kind: ScopeKind::Fixed,
                description: match &ai_choice {
                    Some((_, cap)) => format!("{} · {}", cap.scope.human_target(),
                        record.ai_model.as_ref().expect("AI choice has a model").provider),
                    None if permission.requests_install_ai() => "Owner-configured model (no eligible model selected for this review)".into(),
                    None => permission.scope.human_target(),
                },
            },
            condition: permission.when.as_ref().map(serde_json::to_string).transpose()
                .map_err(|error| format!("encode displayed permission condition: {error}"))?,
            uses: permission.uses.iter().map(|usage| PermissionUse {
                function: usage.entry.clone(),
                purpose: usage.purpose.current().to_string(),
            }).collect(),
            current,
            supported_choices: if selectable { vec![PermissionChoice::AllowAlways, PermissionChoice::Deny] } else { Vec::new() },
            unsupported_reason: (!selectable).then(|| if administrator {
                "This is a system permission. An administrator must approve it when this third-party app uses it.".into()
            } else if current.is_some() {
                if ai_choice.is_some() {
                    "This choice takes effect only after verified installation. You can turn it off in Settings → Applications.".into()
                } else {
                    "Your choice is saved. Change it in Settings → Applications.".into()
                }
            } else {
                "Installing the app does not grant this access. It is decided when the relevant action is used.".into()
            }),
        })
    }).collect::<Result<Vec<_>, String>>()?;
    let mut disclosures = Vec::new();
    if let Some(delivery) = &record.delivery {
        disclosures.push(ReviewDetail {
            label: "APT delivery plan digest (comparison only)".into(),
            value: delivery.digest.clone(),
        });
        for package in &delivery.packages {
            disclosures.push(ReviewDetail {
                label: format!("Install or upgrade package {}", package.package),
                value: format!("{} [{}]", package.version, package.architecture),
            });
        }
    }
    let arguments: std::collections::BTreeMap<_, _> = disclosure
        .permissions
        .iter()
        .flat_map(|permission| &permission.uses)
        .filter(|usage| !usage.arguments.is_empty())
        .map(|usage| (&usage.entry, &usage.arguments))
        .collect();
    for (entry, arguments) in arguments {
        disclosures.push(ReviewDetail {
            label: format!("Argument constraints for {entry}"),
            value: serde_json::to_string(arguments)
                .map_err(|error| format!("encode displayed App arguments: {error}"))?,
        });
    }
    if let Some(service) = &disclosure.service {
        disclosures.push(ReviewDetail {
            label: "Service lifecycle".into(),
            value: serde_json::to_string(&service.lifecycle).map_err(|error| error.to_string())?,
        });
        disclosures.push(ReviewDetail {
            label: "System Agent MCP enabled".into(),
            value: service.access.system_agent.to_string(),
        });
    }
    for call in &disclosure.app_calls {
        disclosures.push(ReviewDetail {
            label: "Calls another App's tool".into(),
            value: call.clone(),
        });
    }
    for (tool, access) in &disclosure.app_access {
        disclosures.push(ReviewDetail {
            label: format!("Tool {tool} may be called by Apps"),
            value: serde_json::to_string(access).map_err(|error| error.to_string())?,
        });
    }
    if let Some(policy) = &disclosure.ai_policy {
        disclosures.push(ReviewDetail {
            label: if record.ai_model.is_some() {
                "AI policy (included only if you explicitly allow the AI choice)".into()
            } else {
                "AI policy (separate consent required)".into()
            },
            value: serde_json::to_string_pretty(policy).map_err(|error| error.to_string())?,
        });
    }
    if let Some(desktop) = &disclosure.desktop {
        disclosures.push(ReviewDetail {
            label: "Desktop entry and file types requested".into(),
            value: serde_json::to_string(&desktop.mime_types).map_err(|error| error.to_string())?,
        });
    }
    for gui in &disclosure.gui_entries {
        disclosures.push(ReviewDetail {
            label: format!(
                "GUI {}: execution target",
                gui.name.as_deref().unwrap_or("(default)")
            ),
            value: serde_json::to_string(gui)
                .map_err(|error| format!("encode displayed GUI entry: {error}"))?,
        });
    }
    let actions = if status == ReviewStatus::Pending {
        vec![
            ReviewAction::Cancel,
            match kind {
                ReviewKind::Activation => ReviewAction::ConfirmActivation,
                _ => ReviewAction::ConfirmInstall,
            },
        ]
    } else {
        Vec::new()
    };
    stamped(
        record.owner_uid,
        SystemReview {
            schema_version: yuosd_client::system_review::SCHEMA_VERSION,
            id: record.id.clone(),
            revision: 0,
            kind,
            status,
            status_message: None,
            subject: ReviewSubject {
                app_id: Some(record.manifest.id.clone()),
                name: record.manifest.name.current().to_string(),
                version: Some(record.manifest.version.clone()),
                publisher: record.package.publisher_key_id.clone(),
            },
            initiator: record.requester.clone(),
            context: vec![
                ReviewDetail {
                    label: "Package digest".into(),
                    value: record.package.content_digest.clone(),
                },
                ReviewDetail {
                    label: "Trust tier".into(),
                    value: record.package.tier.clone(),
                },
                ReviewDetail {
                    label: "Requested at (Unix seconds)".into(),
                    value: record.requested_at.to_string(),
                },
                ReviewDetail {
                    label: "Expires at (Unix seconds)".into(),
                    value: record.expires_at.to_string(),
                },
            ],
            permissions,
            disclosures,
            changes: None,
            contract_digest: Some(record.contract_digest.clone()),
            actions,
            requires_administrator: false,
        },
    )
}

pub(super) fn legacy(owner: u32, review: LegacyReview) -> Result<SystemReview, String> {
    let (request, mut status) = match review {
        LegacyReview::Pending(request) => (*request, ReviewStatus::Pending),
        LegacyReview::Resolved(resolved) => (
            resolved.request,
            match resolved.decision.outcome {
                approvals::Outcome::Approved => ReviewStatus::Completed,
                approvals::Outcome::Denied => ReviewStatus::Cancelled,
            },
        ),
    };
    if request.owner_uid != Some(owner) {
        return Err("approval is not owned by this user".into());
    }
    let verb = Verb::parse(&request.verb).ok_or("approval has an unknown capability")?;
    let (capability, current_risk) = approvals::canonical_capability(verb, request.scope.clone())?;
    let meta = catalog::lookup(verb).ok_or("approval capability has no OS metadata")?;
    let restoration = request
        .session
        .starts_with(approvals::app_policy::SESSION_PREFIX);
    let administrator = approvals::requires_administrator(&request);
    let coarse_prompt = approvals::app_policy::parse_coarse_prompt_session(&request.session);
    let app_call_prompt = approvals::app_policy::parse_app_call_prompt_session(&request.session);
    let calendar_invitation_subject = approvals::is_calendar_invitation_approval(&request);
    let inferred_app_id = coarse_prompt
        .map(|(_, app_id, _)| app_id)
        .or_else(|| app_call_prompt.map(|(_, caller_id, _)| caller_id))
        .or_else(|| calendar_invitation_subject.then_some("yuos-mail"));
    let coarse_perm = coarse_prompt
        .map(|(_, _, perm)| perm)
        .or_else(|| crate::caps::AppPermission::from_verb_scope(verb, &request.scope));
    let mut subject = if let Some(app_id) = inferred_app_id {
        match super::super::app_sessions::installed_app(app_id) {
            Ok(app) => ReviewSubject {
                app_id: Some(app.manifest.id.clone()),
                name: app.manifest.name.current().to_string(),
                version: Some(app.manifest.version.clone()),
                publisher: app
                    .require_verified()
                    .ok()
                    .and_then(|pkg| PackageRef::of(pkg).publisher_key_id),
            },
            Err(_) => ReviewSubject {
                app_id: Some(app_id.to_string()),
                name: app_id.to_string(),
                version: None,
                publisher: None,
            },
        }
    } else if restoration {
        ReviewSubject {
            app_id: None,
            name: "App permission restoration".into(),
            version: None,
            publisher: None,
        }
    } else if request.context.is_some() {
        ReviewSubject {
            app_id: Some("com.yuos.Agent".into()),
            name: "Yu Agent".into(),
            version: None,
            publisher: None,
        }
    } else {
        ReviewSubject {
            app_id: None,
            name: meta.label.en().to_string(),
            version: None,
            publisher: None,
        }
    };
    let mut uses = Vec::new();
    let mut status_message = None;
    let mut supported_choices = Vec::new();
    if status == ReviewStatus::Pending {
        if restoration {
            match super::super::app_permissions::approval_app(&request) {
                Ok(app) => {
                    subject = ReviewSubject {
                        app_id: Some(app.manifest.id.clone()),
                        name: app.manifest.name.current().to_string(),
                        version: Some(app.manifest.version.clone()),
                        publisher: PackageRef::of(app.require_verified()?).publisher_key_id,
                    };
                    let disclosure =
                        crate::apps::permission_review::PermissionReview::from_manifest(
                            &app.manifest,
                        )?;
                    for permission in disclosure.permissions {
                        let matches = permission.verb == verb && permission.scope == request.scope;
                        if matches {
                            uses.extend(permission.uses.into_iter().map(|usage| PermissionUse {
                                function: usage.entry,
                                purpose: usage.purpose.current().to_string(),
                            }));
                        }
                    }
                    supported_choices = vec![PermissionChoice::Deny, PermissionChoice::Restore];
                }
                Err(error) => {
                    status = ReviewStatus::Stale;
                    status_message = Some(error);
                }
            }
        } else {
            match approvals::supported_durations(&request) {
                Ok(durations) => {
                    supported_choices.push(PermissionChoice::Deny);
                    supported_choices.extend(durations.into_iter().map(
                        |duration| match duration {
                            GrantDuration::Once => PermissionChoice::AllowOnce,
                            GrantDuration::Session => PermissionChoice::AllowSession,
                            GrantDuration::Forever => PermissionChoice::AllowForever,
                        },
                    ));
                }
                Err(error) => {
                    status = ReviewStatus::Stale;
                    status_message = Some(error);
                }
            }
        }
    }
    let unsupported_reason = supported_choices
        .is_empty()
        .then(|| "This request is no longer available for a permission decision.".to_string());
    let actions = if status == ReviewStatus::Pending {
        vec![ReviewAction::Cancel, ReviewAction::ApplyChoices]
    } else {
        Vec::new()
    };
    let desktop_effect = approvals::is_desktop_effect_approval(
        verb,
        &request.session,
        request.operation_digest.as_deref(),
    );
    let calendar_invitation = approvals::is_calendar_invitation_approval(&request);
    let desktop_visual =
        approvals::is_desktop_visual_approval(&capability, request.operation_digest.as_deref());
    let agent = request.context == Some(crate::caps::ConsentContext::Attended)
        && request.execution.is_some()
        && request.operation_digest.is_none()
        && !administrator;
    let diagnostic = agent && super::super::login_session::is_diagnostic(&capability);
    if diagnostic {
        // Approved as one group, so it offers the group's highest-risk choices.
        supported_choices.retain(|choice| *choice != PermissionChoice::AllowForever);
    }
    let mut context = vec![
        ReviewDetail {
            label: "Technical scope".into(),
            value: capability.scope.to_string(),
        },
        ReviewDetail {
            label: "Session".into(),
            value: request.session.clone(),
        },
        ReviewDetail {
            label: "Requested at (Unix seconds)".into(),
            value: request.requested_at.to_string(),
        },
    ];
    if !request.reason.trim().is_empty() && !diagnostic {
        context.push(ReviewDetail {
            label: if desktop_effect || calendar_invitation {
                "Requested action"
            } else {
                "Requester-supplied reason"
            }
            .into(),
            value: request.reason.clone(),
        });
    }
    if let Some(consent) = request.context {
        context.push(ReviewDetail {
            label: "Execution consent context".into(),
            value: serde_json::to_string(&consent).map_err(|error| error.to_string())?,
        });
    }
    if let Some(digest) = &request.operation_digest {
        context.push(ReviewDetail {
            label: "Exact operation digest".into(),
            value: digest.clone(),
        });
    }
    let disclosures = if restoration {
        vec![ReviewDetail {
            label: "Restoration".into(),
            value: "Restores the existing App policy only; it does not mint execution authority."
                .into(),
        }]
    } else if calendar_invitation {
        vec![ReviewDetail {
            label: "One local Calendar change".into(),
            value: "Only this invitation can be changed once, within five minutes of the request. This does not send an RSVP.".into(),
        }]
    } else if desktop_visual {
        vec![ReviewDetail {
            label: "One window for this task".into(),
            value: "The selected model can receive images of this window and left-click its currently visible pixels for up to five minutes, ending sooner when the task ends or you revoke access.".into(),
        }]
    } else if desktop_effect {
        vec![if verb == Verb::SYS_POWER {
            ReviewDetail {
                label: "Single power action".into(),
                value: "Applies only to the selected power action in the current desktop login. This is not a standing power permission.".into(),
            }
        } else {
            ReviewDetail {
                label: "Single launch".into(),
                value: "Applies only to this selection in the current desktop login. The App's own activation and permissions are separate.".into(),
            }
        }]
    } else if agent {
        vec![ReviewDetail {
            label: "Allow for Session".into(),
            value: "Yu Agent keeps this permission until you sign out of this desktop.".into(),
        }]
    } else {
        [
            ("Once", GrantDuration::Once),
            ("Session", GrantDuration::Session),
            ("Reusable", GrantDuration::Forever),
        ]
        .into_iter()
        .map(|(label, duration)| {
            let (seconds, uses) = duration.limits();
            let period = if seconds % 86400 == 0 {
                format!("{} days", seconds / 86400)
            } else if seconds % 3600 == 0 {
                format!("{} hours", seconds / 3600)
            } else {
                format!("{seconds} seconds")
            };
            let uses = if uses == 1 {
                "One use".into()
            } else {
                format!("Up to {uses} uses")
            };
            ReviewDetail {
                label: format!("{label} grant ceiling"),
                value: format!(
                    "{uses} within {period}. You can end this permission earlier by revoking it."
                ),
            }
        })
        .collect()
    };
    if administrator {
        context.push(ReviewDetail {
            label: "Administrator approval".into(),
            value: if verb == Verb::SYS_ROOT_EXEC {
                "This command runs as root. Only an administrator can approve it."
            } else {
                "A third-party App is asking for a system permission. Only an administrator can approve it."
            }
            .into(),
        });
    }
    stamped(
        owner,
        SystemReview {
            schema_version: yuosd_client::system_review::SCHEMA_VERSION,
            id: request.id.clone(),
            revision: 0,
            kind: ReviewKind::Capability,
            status,
            status_message,
            subject,
            initiator: request
                .requester
                .clone()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| format!("uid:{owner}")),
            context,
            permissions: vec![ReviewPermission {
                id: request.id,
                verb: coarse_perm
                    .map(|perm| perm.as_str().to_string())
                    .unwrap_or(request.verb),
                label: if diagnostic {
                    "System diagnostics".to_string()
                } else {
                    coarse_perm
                        .map(|perm| perm.label().to_string())
                        .unwrap_or_else(|| meta.label.current().to_string())
                },
                blurb: if diagnostic {
                    "Read service status, crash reports, and system logs and events. Allow for Session covers all three.".to_string()
                } else {
                    coarse_perm
                        .map(|perm| perm.description().to_string())
                        .unwrap_or_else(|| meta.blurb.current().to_string())
                },
                risk: if diagnostic {
                    ReviewRisk::High
                } else {
                    coarse_perm
                        .map(|perm| risk(perm.risk()))
                        .unwrap_or_else(|| risk(current_risk))
                },
                scope: ReviewScope {
                    kind: ScopeKind::Fixed,
                    description: if diagnostic {
                        "Service status · Crash reports · System events".to_string()
                    } else {
                        coarse_perm
                            .map(|perm| perm.label().to_string())
                            .unwrap_or_else(|| capability.scope.human_target())
                    },
                },
                condition: None,
                uses,
                current: (restoration && status == ReviewStatus::Pending)
                    .then_some(PermissionChoice::Deny),
                supported_choices,
                unsupported_reason,
            }],
            disclosures,
            changes: None,
            contract_digest: None,
            actions,
            requires_administrator: administrator,
        },
    )
}

pub(in crate::yuosd) fn get(owner: u32, id: &str) -> Result<SystemReview, String> {
    #[cfg(target_os = "linux")]
    if id.starts_with("pg-") {
        return super::super::package_transactions::stop_review::get_view(owner, id);
    }
    if id.starts_with("ph-") {
        return super::super::phone_approvals::get_view(owner, id);
    }
    if id.starts_with("rv-") {
        app(&crate::approvals::system_review::get(owner, id)?)
    } else {
        legacy(owner, approvals::presentation::legacy_get(owner, id)?)
    }
}

pub(super) fn pending(owner: u32, limit: usize) -> Result<PendingReviews, String> {
    let mut records = crate::approvals::system_review::pending(owner, limit)?
        .iter()
        .map(|record| Ok((record.requested_at, app(record)?)))
        .collect::<Result<Vec<_>, String>>()?;
    for request in approvals::presentation::legacy_pending(owner)? {
        let at = request.requested_at;
        records.push((at, legacy(owner, LegacyReview::Pending(Box::new(request)))?));
    }
    #[cfg(target_os = "linux")]
    records.extend(super::super::package_transactions::stop_review::pending_views(owner)?);
    records.extend(super::super::phone_approvals::pending_view(owner)?);
    records.sort_by_key(|(at, review)| (*at, review.id.clone()));
    let pending = PendingReviews {
        reviews: records
            .into_iter()
            .take(limit)
            .map(|(_, view)| view)
            .collect(),
    };
    pending.validate().map_err(|error| error.to_string())?;
    Ok(pending)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/system_review/presentation.rs"
    ));
}
