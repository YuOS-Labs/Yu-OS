//! Projection into the one OS terminal/desktop review contract.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::approvals::{
    self,
    presentation::LegacyReview,
    system_review::{permission_choices, ReviewRecord},
    GrantDuration,
};
use crate::apps::permission_review::PermissionReview;
use crate::caps::{catalog, PermissionTier, Risk, Verb};
use crate::i18n::{current_locale, translate, Locale, LocalizedStr, LocalizedText};
use crate::provenance::runtime::PackageRef;
use crate::provenance::Ceiling;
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

/// Number the displayed state. Its English text identifies that state, so a
/// change of the display language cannot invalidate or alter a decision.
///
/// Presenters find some `context` and `disclosures` rows by their label;
/// those labels stay English in every language.
pub(in crate::yuosd) fn stamped(
    owner: u32,
    describe: impl Fn(Locale) -> Result<SystemReview, String>,
) -> Result<SystemReview, String> {
    let english = describe(Locale::En)?;
    english.validate().map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(&english)
        .map_err(|error| format!("encode system review projection: {error}"))?;
    let revision =
        approvals::presentation::revision(owner, &english.id, &crate::crypto::sha256_hex(&bytes))?;
    let mut review = match current_locale() {
        Locale::En => english,
        locale => describe(locale)?,
    };
    review.validate().map_err(|error| error.to_string())?;
    review.revision = revision;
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
    let ceiling = Ceiling::for_package(tier, false, &record.package.id);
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
    stamped(record.owner_uid, |locale| {
        describe_app(record, &disclosure, &previous, &ceiling, status, kind, locale)
    })
}

fn describe_app(
    record: &ReviewRecord,
    disclosure: &PermissionReview,
    previous: &BTreeMap<String, bool>,
    ceiling: &Ceiling,
    status: ReviewStatus,
    kind: ReviewKind,
    locale: Locale,
) -> Result<SystemReview, String> {
    let permissions = disclosure.permissions.iter().map(|permission| {
        let ai_choice = record.ai_choice(permission, ceiling)?;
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
                && permission.persistent_cap(ceiling).is_some()));
        Ok(ReviewPermission {
            id,
            verb: permission.verb.as_str().to_string(),
            label: permission.permission.label().get(locale).into(),
            blurb: if permission.requests_install_ai() {
                locale.pick(
                    "Optional. Allows this App's declared AI policy for this model after installation. The App may send text to the provider shown. Leaving AI off does not block the App.",
                    "可选。允许此 App 声明的 AI 策略在安装后用于此模型。此 App 可能会将文本发送给所示的提供商。不开启 AI 不会阻止此 App。",
                ).into()
            } else {
                permission.permission.description().get(locale).into()
            },
            risk: risk(permission.risk),
            scope: ReviewScope {
                kind: ScopeKind::Fixed,
                description: match &ai_choice {
                    Some((_, cap)) => format!("{} · {}", cap.scope.human_target(locale),
                        record.ai_model.as_ref().expect("AI choice has a model").provider),
                    None if permission.requests_install_ai() => locale.pick(
                        "Owner-configured model (no eligible model selected for this review)",
                        "所有者配置的模型（本次查看没有选定符合条件的模型）",
                    ).into(),
                    None => permission.scope.human_target(locale),
                },
            },
            condition: permission.when.as_ref().map(serde_json::to_string).transpose()
                .map_err(|error| format!("encode displayed permission condition: {error}"))?,
            uses: permission.uses.iter().map(|usage| PermissionUse {
                function: usage.entry.clone(),
                purpose: usage.purpose.get(locale).to_string(),
            }).collect(),
            current,
            supported_choices: if selectable { vec![PermissionChoice::AllowAlways, PermissionChoice::Deny] } else { Vec::new() },
            unsupported_reason: (!selectable).then(|| if administrator {
                locale.pick(
                    "This is a system permission. An administrator must approve it when this third-party app uses it.",
                    "这是系统权限。此第三方 App 使用它时，必须由管理员批准。",
                )
            } else if current.is_some() {
                if ai_choice.is_some() {
                    locale.pick(
                        "This choice takes effect only after verified installation. You can turn it off in Settings → Applications.",
                        "此选择仅在经过验证的安装完成后生效。你可以在“设置”→“应用程序”中将其关闭。",
                    )
                } else {
                    locale.pick(
                        "Your choice is saved. Change it in Settings → Applications.",
                        "你的选择已存储。可在“设置”→“应用程序”中更改。",
                    )
                }
            } else if permission.permission.tier() == PermissionTier::SettingsOnly {
                locale.pick(
                    "Installing the app does not grant this access. You can turn it on in Settings → Applications.",
                    "安装此 App 不会授予此访问权限。你可以在“设置”→“应用程序”中将其打开。",
                )
            } else {
                locale.pick(
                    "Installing the app does not grant this access. It is decided when the relevant action is used.",
                    "安装此 App 不会授予此访问权限。使用相关操作时再作决定。",
                )
            }).map(str::to_string),
        })
    }).collect::<Result<Vec<_>, String>>()?;
    let mut disclosures = Vec::new();
    if let Some(delivery) = &record.delivery {
        disclosures.push(ReviewDetail {
            label: locale.pick("APT delivery plan digest (comparison only)", "APT 交付计划摘要（仅供比对）").into(),
            value: delivery.digest.clone(),
        });
        for package in &delivery.packages {
            disclosures.push(ReviewDetail {
                label: format!("{} {}",
                    locale.pick("Install or upgrade package", "安装或升级软件包"), package.package),
                value: format!("{} [{}]", package.version, package.architecture),
            });
        }
    }
    let arguments: BTreeMap<_, _> = disclosure
        .permissions
        .iter()
        .flat_map(|permission| &permission.uses)
        .filter(|usage| !usage.arguments.is_empty())
        .map(|usage| (&usage.entry, &usage.arguments))
        .collect();
    for (entry, arguments) in arguments {
        disclosures.push(ReviewDetail {
            label: locale.pick(
                format!("Argument constraints for {entry}"),
                format!("{entry} 的参数限制"),
            ),
            value: serde_json::to_string(arguments)
                .map_err(|error| format!("encode displayed App arguments: {error}"))?,
        });
    }
    if let Some(service) = &disclosure.service {
        disclosures.push(ReviewDetail {
            label: locale.pick("Service lifecycle", "服务生命周期").into(),
            value: serde_json::to_string(&service.lifecycle).map_err(|error| error.to_string())?,
        });
        disclosures.push(ReviewDetail {
            label: locale.pick("System Agent MCP enabled", "已启用系统 Agent MCP").into(),
            value: service.access.system_agent.to_string(),
        });
    }
    for call in &disclosure.app_calls {
        disclosures.push(ReviewDetail {
            label: locale.pick("Calls another App's tool", "调用其他 App 的工具").into(),
            value: call.clone(),
        });
    }
    for (tool, access) in &disclosure.app_access {
        disclosures.push(ReviewDetail {
            label: locale.pick(
                format!("Tool {tool} may be called by Apps"),
                format!("工具 {tool} 可被 App 调用"),
            ),
            value: serde_json::to_string(access).map_err(|error| error.to_string())?,
        });
    }
    if let Some(policy) = &disclosure.ai_policy {
        disclosures.push(ReviewDetail {
            label: if record.ai_model.is_some() {
                locale.pick(
                    "AI policy (included only if you explicitly allow the AI choice)",
                    "AI 策略（仅当你明确允许 AI 选项时才包含）",
                )
            } else {
                locale.pick("AI policy (separate consent required)", "AI 策略（需要单独同意）")
            }
            .into(),
            value: serde_json::to_string_pretty(policy).map_err(|error| error.to_string())?,
        });
    }
    if let Some(desktop) = &disclosure.desktop {
        disclosures.push(ReviewDetail {
            label: locale.pick("Desktop entry and file types requested", "请求的桌面入口和文件类型").into(),
            value: serde_json::to_string(&desktop.mime_types).map_err(|error| error.to_string())?,
        });
    }
    for gui in &disclosure.gui_entries {
        disclosures.push(ReviewDetail {
            label: locale.pick(
                format!("GUI {}: execution target", gui.name.as_deref().unwrap_or("(default)")),
                format!("图形界面 {}：执行目标", gui.name.as_deref().unwrap_or("（默认）")),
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
    Ok(SystemReview {
        schema_version: yuosd_client::system_review::SCHEMA_VERSION,
        id: record.id.clone(),
        revision: 0,
        kind,
        status,
        status_message: None,
        subject: ReviewSubject {
            app_id: Some(record.manifest.id.clone()),
            name: record.manifest.name.get(locale).to_string(),
            version: Some(record.manifest.version.clone()),
            publisher: record.package.publisher_key_id.clone(),
        },
        initiator: record.requester.clone(),
        context: vec![
            ReviewDetail {
                label: locale.pick("Package digest", "软件包摘要").into(),
                value: record.package.content_digest.clone(),
            },
            ReviewDetail {
                label: locale.pick("Trust tier", "信任级别").into(),
                value: record.package.tier.clone(),
            },
            ReviewDetail {
                label: locale.pick("Requested at (Unix seconds)", "请求时间（Unix 秒）").into(),
                value: record.requested_at.to_string(),
            },
            ReviewDetail {
                label: locale.pick("Expires at (Unix seconds)", "过期时间（Unix 秒）").into(),
                value: record.expires_at.to_string(),
            },
        ],
        permissions,
        disclosures,
        changes: None,
        contract_digest: Some(record.contract_digest.clone()),
        actions,
        requires_administrator: false,
    })
}

/// Who a review is about, before the name is put into one language.
struct Subject {
    app_id: Option<String>,
    name: LocalizedText,
    version: Option<String>,
    publisher: Option<String>,
}

/// Why a request can no longer be decided. Callers of `approvals` get these in
/// English; the review shows them to a person.
const STALE_REASONS: [LocalizedStr; 4] = [
    approvals::EXECUTION_ENDED,
    approvals::INVITATION_EXPIRED,
    approvals::app_policy::REQUEST_STALE,
    super::super::app_permissions::NOT_DECLARED,
];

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
            Ok(app) => Subject {
                app_id: Some(app.manifest.id.clone()),
                name: app.manifest.name.clone(),
                version: Some(app.manifest.version.clone()),
                publisher: app
                    .require_verified()
                    .ok()
                    .and_then(|pkg| PackageRef::of(pkg).publisher_key_id),
            },
            Err(_) => Subject {
                app_id: Some(app_id.to_string()),
                name: LocalizedText::en(app_id),
                version: None,
                publisher: None,
            },
        }
    } else if restoration {
        Subject {
            app_id: None,
            name: LocalizedStr::new("App permission restoration").zh("恢复 App 权限").into(),
            version: None,
            publisher: None,
        }
    } else if request.context.is_some() {
        Subject {
            app_id: Some("com.yuos.Agent".into()),
            name: LocalizedText::en("Yu Agent"),
            version: None,
            publisher: None,
        }
    } else {
        Subject {
            app_id: None,
            name: meta.label.into(),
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
                    subject = Subject {
                        app_id: Some(app.manifest.id.clone()),
                        name: app.manifest.name.clone(),
                        version: Some(app.manifest.version.clone()),
                        publisher: PackageRef::of(app.require_verified()?).publisher_key_id,
                    };
                    let disclosure = PermissionReview::from_manifest(&app.manifest)?;
                    for permission in disclosure.permissions {
                        let matches = permission.verb == verb && permission.scope == request.scope;
                        if matches {
                            uses.extend(permission.uses);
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
    stamped(owner, |locale| {
        let mut context = vec![
            ReviewDetail {
                label: locale.pick("Technical scope", "技术范围").into(),
                value: capability.scope.to_string(),
            },
            ReviewDetail {
                label: "Session".into(),
                value: request.session.clone(),
            },
            ReviewDetail {
                label: locale.pick("Requested at (Unix seconds)", "请求时间（Unix 秒）").into(),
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
                label: locale.pick("Exact operation digest", "确切操作摘要").into(),
                value: digest.clone(),
            });
        }
        let disclosures = if restoration {
            vec![ReviewDetail {
                label: locale.pick("Restoration", "恢复").into(),
                value: locale.pick(
                    "Restores the existing App policy only; it does not mint execution authority.",
                    "仅恢复现有的 App 策略；不会产生执行权限。",
                ).into(),
            }]
        } else if calendar_invitation {
            vec![ReviewDetail {
                label: locale.pick("One local Calendar change", "一次本地日历更改").into(),
                value: locale.pick(
                    "Only this invitation can be changed once, within five minutes of the request. This does not send an RSVP.",
                    "只能在请求后的五分钟内更改这一个邀请一次。不会发送回复。",
                ).into(),
            }]
        } else if desktop_visual {
            vec![ReviewDetail {
                label: locale.pick("One window for this task", "此任务可用的一个窗口").into(),
                value: locale.pick(
                    "The selected model can receive images of this window and left-click its currently visible pixels for up to five minutes, ending sooner when the task ends or you revoke access.",
                    "所选模型可以接收此窗口的图像，并左键点击其当前可见的像素，最长五分钟；任务结束或你撤销访问权限时会提前结束。",
                ).into(),
            }]
        } else if desktop_effect {
            vec![if verb == Verb::SYS_POWER {
                ReviewDetail {
                    label: "Single power action".into(),
                    value: locale.pick(
                        "Applies only to the selected power action in the current desktop login. This is not a standing power permission.",
                        "仅适用于当前桌面登录中所选的电源操作。这不是长期的电源权限。",
                    ).into(),
                }
            } else {
                ReviewDetail {
                    label: "Single launch".into(),
                    value: locale.pick(
                        "Applies only to this selection in the current desktop login. The App's own activation and permissions are separate.",
                        "仅适用于当前桌面登录中的这次选择。App 自身的启用和权限另行决定。",
                    ).into(),
                }
            }]
        } else if agent {
            vec![ReviewDetail {
                label: locale.pick("Allow for Session", "本次会话允许").into(),
                value: locale.pick(
                    "Yu Agent keeps this permission until you sign out of this desktop.",
                    "Yu Agent 会保留此权限，直到你退出登录此桌面。",
                ).into(),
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
                let (amount, unit) = if seconds % 86400 == 0 {
                    (seconds / 86400, locale.pick("days", "天"))
                } else if seconds % 3600 == 0 {
                    (seconds / 3600, locale.pick("hours", "小时"))
                } else {
                    (seconds, locale.pick("seconds", "秒"))
                };
                let uses = if uses == 1 {
                    locale.pick("One use", "使用一次").to_string()
                } else {
                    locale.pick(format!("Up to {uses} uses"), format!("最多使用 {uses} 次"))
                };
                ReviewDetail {
                    label: format!("{label} grant ceiling"),
                    value: locale.pick(
                        format!("{uses} within {amount} {unit}. You can end this permission earlier by revoking it."),
                        format!("{amount} {unit}内{uses}。你可以通过撤销提前结束此权限。"),
                    ),
                }
            })
            .collect()
        };
        if administrator {
            context.push(ReviewDetail {
                label: locale.pick("Administrator approval", "管理员批准").into(),
                value: if verb == Verb::SYS_ROOT_EXEC {
                    locale.pick(
                        "This command runs as root. Only an administrator can approve it.",
                        "此命令以 root 身份运行。只有管理员可以批准。",
                    )
                } else {
                    locale.pick(
                        "A third-party App is asking for a system permission. Only an administrator can approve it.",
                        "第三方 App 正在请求系统权限。只有管理员可以批准。",
                    )
                }
                .into(),
            });
        }
        Ok(SystemReview {
            schema_version: yuosd_client::system_review::SCHEMA_VERSION,
            id: request.id.clone(),
            revision: 0,
            kind: ReviewKind::Capability,
            status,
            status_message: status_message
                .as_deref()
                .map(|message| translate(message, &STALE_REASONS, locale).to_string()),
            subject: ReviewSubject {
                app_id: subject.app_id.clone(),
                name: subject.name.get(locale).to_string(),
                version: subject.version.clone(),
                publisher: subject.publisher.clone(),
            },
            initiator: request
                .requester
                .clone()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| format!("uid:{owner}")),
            context,
            permissions: vec![ReviewPermission {
                id: request.id.clone(),
                verb: coarse_perm.map_or(request.verb.as_str(), |perm| perm.as_str()).to_string(),
                label: if diagnostic {
                    locale.pick("System diagnostics", "系统诊断")
                } else {
                    coarse_perm.map_or(meta.label, |perm| perm.label()).get(locale)
                }
                .to_string(),
                blurb: if diagnostic {
                    locale.pick(
                        "Read service status, crash reports, and system logs and events. Allow for Session covers all three.",
                        "读取服务状态、崩溃报告以及系统日志和事件。“本次会话允许”涵盖全部三项。",
                    )
                } else {
                    coarse_perm.map_or(meta.blurb, |perm| perm.description()).get(locale)
                }
                .to_string(),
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
                        locale
                            .pick(
                                "Service status · Crash reports · System events",
                                "服务状态 · 崩溃报告 · 系统事件",
                            )
                            .to_string()
                    } else {
                        coarse_perm.map_or_else(
                            || capability.scope.human_target(locale),
                            |perm| perm.label().get(locale).to_string(),
                        )
                    },
                },
                condition: None,
                uses: uses
                    .iter()
                    .map(|usage| PermissionUse {
                        function: usage.entry.clone(),
                        purpose: usage.purpose.get(locale).to_string(),
                    })
                    .collect(),
                current: (restoration && status == ReviewStatus::Pending)
                    .then_some(PermissionChoice::Deny),
                supported_choices: supported_choices.clone(),
                unsupported_reason: supported_choices.is_empty().then(|| {
                    locale
                        .pick(
                            "This request is no longer available for a permission decision.",
                            "此请求已无法再作权限决定。",
                        )
                        .to_string()
                }),
            }],
            disclosures,
            changes: None,
            contract_digest: None,
            actions: actions.clone(),
            requires_administrator: administrator,
        })
    })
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

const WAIT: Duration = Duration::from_secs(60);

/// Processes other than `yuosd` write review files too, so the files
/// themselves are what announces a change.
#[cfg(target_os = "linux")]
fn changes() -> Result<crate::watch::inotify_impl::InotifyFd, String> {
    let watch = crate::watch::inotify_impl::InotifyFd::new()?;
    crate::yuosd::package_transactions::initialize()?;
    let [requests, apps] = approvals::review_dirs();
    for path in [
        requests,
        apps,
        crate::yuosd::package_transactions::stop_review::directory(),
        crate::yuosd::phone_approvals::ROOT.into(),
    ] {
        crate::storage::ensure_private_dir(&path).map_err(|error| error.to_string())?;
        watch.add_watch(
            &path.to_string_lossy(),
            libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_DELETE,
        )?;
    }
    Ok(watch)
}

/// Blocks until the open reviews are no longer the ones in `seen`, each named
/// `id:revision`, or until [`WAIT`] has passed.
pub(super) fn wait(owner: u32, limit: usize, seen: &[String]) -> Result<PendingReviews, String> {
    #[cfg(target_os = "linux")]
    let changes = changes()?;
    let until = Instant::now() + WAIT;
    loop {
        let current = pending(owner, limit)?;
        let left = until.saturating_duration_since(Instant::now());
        let open: Vec<String> = current
            .reviews
            .iter()
            .map(|review| format!("{}:{}", review.id, review.revision))
            .collect();
        if left.is_zero() || open != seen {
            return Ok(current);
        }
        // An open review can expire, which changes no file.
        let idle = if seen.is_empty() { left } else { left.min(Duration::from_secs(1)) };
        #[cfg(target_os = "linux")]
        crate::watch::inotify_impl::read_events(changes.as_raw_fd(), idle.as_millis() as i32);
        #[cfg(not(target_os = "linux"))]
        std::thread::sleep(idle.min(Duration::from_secs(1)));
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/system_review/presentation.rs"
    ));
}
