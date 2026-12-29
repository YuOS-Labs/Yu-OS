use super::*;
use crate::provenance::{PackageKind, VerifiedPackage, VerifyOptions};
use serde_json::json;

fn isolated(test: impl FnOnce(&std::path::Path)) {
    let _lock = crate::test_env::lock_env();
    let root = tempfile::tempdir().unwrap();
    let _data = crate::test_env::TestEnvVarGuard::set("YUOS_DATA_DIR", root.path().join("data"));
    let _caps =
        crate::test_env::TestEnvVarGuard::set("YUOS_CAPS_DATA_DIR", root.path().join("caps"));
    test(root.path());
}

fn package(root: &std::path::Path) -> VerifiedPackage {
    let source = root.join("app");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("app.json"), r#"{
        "id":"review-app","version":"1.0.0","name":{"en":"Review App"},
        "permissions":["network"]
    }"#).unwrap();
    std::fs::write(source.join("main.py"), "# never executed\n").unwrap();
    crate::test_env::sign_test_package(&source, PackageKind::App, "review-app");
    crate::provenance::verify::verify_package(
        &source,
        &VerifyOptions::new(PackageKind::App),
        &crate::provenance::trust_store(),
    )
    .unwrap()
}

#[test]
fn system_review_shared_app_view_preserves_purpose_scope_arguments_and_non_grant_semantics() {
    isolated(|root| {
        let package = package(root);
        let record = approvals::system_review::submit(
            1000,
            approvals::system_review::ReviewKind::AppInstall,
            &package,
            "terminal".into(),
        )
        .unwrap();
        let view = app(&record).unwrap();
        assert_eq!(view.kind, ReviewKind::Install);
        assert_eq!(view.status, ReviewStatus::Pending);
        assert_eq!(view.permissions[0].scope.kind, ScopeKind::Fixed);
        assert_eq!(
            view.permissions[0].uses[0].purpose,
            crate::caps::AppPermission::Network.description().en()
        );
        assert_eq!(
            view.permissions[0].supported_choices,
            vec![PermissionChoice::AllowAlways, PermissionChoice::Deny]
        );
        assert_eq!(
            view.actions,
            vec![ReviewAction::Cancel, ReviewAction::ConfirmInstall]
        );
        assert_eq!(app(&record).unwrap(), view);
        let confirmed = approvals::system_review::decide_with_permissions(
            1000, &record.id, true, Some(&package), [("network".into(), true)].into(),
        ).unwrap();
        let confirmed = app(&confirmed).unwrap();
        assert_eq!(confirmed.status, ReviewStatus::Confirmed);
        assert!(confirmed.revision > view.revision);
        assert!(confirmed.actions.is_empty());
        let consumed = approvals::system_review::consume(1000, &record.id, &package).unwrap();
        let consumed = app(&consumed).unwrap();
        assert_eq!(consumed.status, ReviewStatus::Consumed);
        assert_ne!(consumed.status, ReviewStatus::Completed);
        assert!(consumed.revision > confirmed.revision);
        assert!(approvals::list_recent(10).is_empty());
    });
}

#[test]
fn system_review_named_gui_targets_require_fresh_protected_confirmation() {
    isolated(|root| {
        let source = root.join("named-gui");
        std::fs::create_dir(&source).unwrap();
        let mut manifest = json!({
            "id":"review-gui","version":"1.0.0","name":{"en":"Independent GUI"},
            "permissions":["microphone"],
            "entry":"command.py","desktop":{"entry":"window.py","exec":"open","entries":{
                "applet":{"entry":"widget.py","exec":"panel","name":{"en":"Independent widget"}}
            }}
        });
        for entry in ["command.py", "window.py", "widget.py", "other.py"] {
            std::fs::write(source.join(entry), "# never executed by review\n").unwrap();
        }
        let seal = |manifest: &serde_json::Value| {
            std::fs::write(source.join("app.json"), serde_json::to_vec(manifest).unwrap()).unwrap();
            let _ = std::fs::remove_file(source.join(crate::provenance::envelope::ENVELOPE_FILE));
            crate::test_env::sign_test_package_with_entrypoints(
                &source, PackageKind::App, "review-gui", &["command.py", "window.py", "widget.py", "other.py"],
            );
            crate::provenance::verify::verify_package(
                &source, &VerifyOptions::new(PackageKind::App), &crate::provenance::trust_store(),
            ).unwrap()
        };
        let package = seal(&manifest);
        let record = approvals::system_review::submit(
            1000, approvals::system_review::ReviewKind::AppActivation, &package, "terminal".into(),
        ).unwrap();
        let view = app(&record).unwrap();
        assert!(view.disclosures.iter().any(|detail|
            detail.label.contains("applet") && detail.value.contains("widget.py")));
        let permission = view.permissions.iter().find(|permission| permission.verb == "device.microphone").unwrap();
        assert_eq!(permission.supported_choices, vec![PermissionChoice::AllowAlways, PermissionChoice::Deny]);
        assert!(approvals::system_review::decide(1001, &record.id, true, Some(&package)).is_err());
        assert!(approvals::system_review::decide(1000, &record.id, true, Some(&package)).is_err());
        approvals::system_review::decide_with_permissions(
            1000, &record.id, true, Some(&package), [(permission.id.clone(), true)].into(),
        ).unwrap();
        approvals::system_review::consume(1000, &record.id, &package).unwrap();
        assert!(approvals::system_review::has_accepted(1000, &package).unwrap());

        manifest["desktop"]["entries"]["applet"]["entry"] = json!("other.py");
        let changed = seal(&manifest);
        assert!(!approvals::system_review::has_accepted(1000, &changed).unwrap());
        let fresh = approvals::system_review::submit(
            1000, approvals::system_review::ReviewKind::AppActivation, &changed, "terminal".into(),
        ).unwrap();
        let fresh = app(&fresh).unwrap();
        assert_eq!(fresh.status, ReviewStatus::Pending);
        assert!(fresh.permissions.iter().all(|permission| permission.supported_choices.is_empty()));
        assert_ne!(fresh.contract_digest, view.contract_digest);
        assert!(fresh.disclosures.iter().any(|detail| detail.label.contains("applet") && detail.value.contains("other.py")));
        assert!(approvals::list_recent(10).is_empty());
    });
}

#[test]
fn system_review_queue_merges_existing_capability_and_app_requests_with_exact_limits() {
    isolated(|root| {
        let package = package(root);
        let record = approvals::system_review::submit(
            1000,
            approvals::system_review::ReviewKind::AppActivation,
            &package,
            "desktop".into(),
        )
        .unwrap();
        let submit = |owner| {
            approvals::submit_owned(
                Verb::SYS_OBSERVE,
                crate::caps::Scope::name("hardware"),
                "terminal",
                "Inspect hardware",
                None,
                Some(owner),
            )
            .unwrap()
        };
        let capability = submit(1000);
        let foreign = submit(1001);
        let reviews = pending(1000, 100).unwrap().reviews;
        assert_eq!(reviews.len(), 2);
        assert!(reviews
            .iter()
            .any(|review| review.id == record.id && review.kind == ReviewKind::Activation));
        assert!(reviews
            .iter()
            .any(|review| review.id == capability && review.kind == ReviewKind::Capability));
        assert!(!reviews.iter().any(|review| review.id == foreign));
        assert_eq!(pending(1000, 1).unwrap().reviews.len(), 1);
        assert_eq!(pending(1000, 0).unwrap().reviews.len(), 0);
        assert!(get(1001, &record.id).is_err());
        assert!(get(1001, &capability).is_err());
    });
}

#[test]
fn system_review_stale_execution_is_visible_but_cannot_offer_choices() {
    isolated(|_| {
        let id = approvals::submit_owned(
            Verb::SYS_OBSERVE,
            crate::caps::Scope::name("hardware"),
            "expired-task",
            "Inspect hardware",
            None,
            Some(1000),
        )
        .unwrap();
        let path = crate::paths::caps_data_dir()
            .join("approvals")
            .join("pending")
            .join(format!("{id}.json"));
        let mut request = approvals::lookup_pending(&id).unwrap();
        request.context = Some(crate::caps::ConsentContext::Attended);
        std::fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
        let review = get(1000, &id).unwrap();
        assert_eq!(review.status, ReviewStatus::Stale);
        assert!(review.status_message.unwrap().contains("execution binding"));
        assert!(review.actions.is_empty());
        assert!(review.permissions[0].supported_choices.is_empty());
        assert_eq!(pending(1000, 100).unwrap().reviews.len(), 1);
    });
}

#[test]
fn system_review_attended_choices_follow_the_authoritys_actual_risk_limits() {
    isolated(|_| {
        approvals::LocalApprovalInvocation::new("typed-review-critical")
            .unwrap()
            .sync_scope(|| {
                let verb = crate::caps::ALL_VERBS
                    .iter()
                    .copied()
                    .find(|verb| catalog::lookup(*verb).unwrap().risk == Risk::Critical)
                    .unwrap();
                let id = approvals::submit_owned_with_context(
                    verb,
                    crate::caps::Scope::Wild,
                    "typed-critical",
                    "Critical operation",
                    Some("terminal".into()),
                    Some(1000),
                    Some(crate::caps::ConsentContext::Attended),
                )
                .unwrap();
                let review = get(1000, &id).unwrap();
                assert_eq!(
                    review.permissions[0].supported_choices,
                    vec![PermissionChoice::Deny, PermissionChoice::AllowOnce]
                );
                assert!(
                    review.disclosures.is_empty(),
                    "one-use agent request must not promise a retained permission: {:?}",
                    review.disclosures
                );
            });
    });
}

fn f3_view_attended(check: impl FnOnce(&approvals::Request, &SystemReview)) {
    isolated(|_| {
        let owner = 42_100;
        approvals::LocalApprovalInvocation::new("task-f3-17")
            .unwrap()
            .sync_scope(|| {
                let id = approvals::submit_owned_with_context(
                    Verb::SYS_OBSERVE,
                    crate::caps::Scope::name("hardware"),
                    "session-f3-29",
                    "Check the report\n核对硬件清单",
                    Some("test-agent".into()),
                    Some(owner),
                    Some(crate::caps::ConsentContext::Attended),
                )
                .unwrap();
                let LegacyReview::Pending(request) =
                    approvals::presentation::legacy_get(owner, &id).unwrap()
                else {
                    panic!("expected a pending capability request");
                };
                let binding = request.execution.as_ref().unwrap();
                assert_eq!(binding.identity.task_id, "task-f3-17");
                assert_ne!(binding.identity.task_id, request.session);
                let direct = legacy(owner, LegacyReview::Pending(request.clone())).unwrap();
                let stored = get(owner, &id).unwrap();
                assert_eq!(direct, stored);
                assert!(get(owner + 1, &id).is_err());
                check(&request, &stored);
            });
    });
}

#[test]
fn f3_view_attended_context_and_choices_remain_owner_scoped() {
    f3_view_attended(|request, review| {
        assert_eq!(review.id, request.id);
        assert_eq!(review.kind, ReviewKind::Capability);
        assert_eq!(review.status, ReviewStatus::Pending);
        assert_eq!(
            review.permissions[0].supported_choices,
            [PermissionChoice::Deny, PermissionChoice::AllowOnce]
        );
        assert!(review
            .context
            .iter()
            .any(|row| row.label == "Session" && row.value == request.session));
        assert!(review.context.iter().any(|row| {
            row.label == "Requester-supplied reason" && row.value == request.reason
        }));
    });
}

#[test]
fn f3_view_legacy_and_get_expose_the_execution_task_id() {
    f3_view_attended(|request, review| {
        let wire = serde_json::to_value(review).unwrap();
        let task = &request.execution.as_ref().unwrap().identity.task_id;
        assert_eq!(wire.get("task_id"), Some(&json!(task)));
    });
}

#[test]
fn f3_view_phone_storage_stops_without_a_temporary_data_directory() {
    use crate::test_env::TestEnvVarGuard;
    use crate::yuosd::phone_approvals::ROOT;
    use std::path::PathBuf;

    // Only resolves the path; nothing here opens it.
    let resolve = || std::panic::catch_unwind(|| PathBuf::from(ROOT));
    isolated(|root| {
        assert_eq!(resolve().unwrap(), root.join("data/phone-approvals"));
        {
            let _unset = TestEnvVarGuard::remove("YUOS_DATA_DIR");
            assert!(resolve().is_err());
        }
        let _system = TestEnvVarGuard::set("YUOS_DATA_DIR", "/var/lib/yuos");
        assert!(resolve().is_err());
    });
}

#[test]
fn f3_view_pending_mixes_phone_and_capability_reviews_in_test_storage() {
    use crate::yuosd::{client_identity::ClientIdentity, phone_approvals};

    isolated(|root| {
        let owner = 42_102;
        let client = ClientIdentity {
            uid: Some(owner),
            ..ClientIdentity::unknown()
        };
        let enroll = json!({
            "name": "Test phone",
            "public_key": format!("{}BAQ", "BAQE".repeat(21)),
            "method": "face",
            "code_version": 2,
        });
        let phone = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(phone_approvals::enroll(enroll, &client))
            .unwrap();
        let phone = phone["id"].as_str().unwrap();
        let file = root.join(format!("data/phone-approvals/{owner}.json"));
        assert!(std::fs::read_to_string(&file).unwrap().contains(phone));

        approvals::LocalApprovalInvocation::new("task-f3-43")
            .unwrap()
            .sync_scope(|| {
                let capability = approvals::submit_owned_with_context(
                    Verb::SYS_OBSERVE,
                    crate::caps::Scope::name("hardware"),
                    "session-f3-47",
                    "Check the hardware",
                    None,
                    Some(owner),
                    Some(crate::caps::ConsentContext::Attended),
                )
                .unwrap();
                let list = pending(owner, 100).unwrap();
                assert_eq!(list.reviews.len(), 2);
                let find = |id: &str| list.reviews.iter().find(|review| review.id == id).unwrap();
                assert_eq!(find(phone).kind, ReviewKind::PhoneApproval);
                assert_eq!(find(phone).task_id, None);
                assert_eq!(find(&capability).task_id.as_deref(), Some("task-f3-43"));
                // Waiting also creates and watches the phone directory.
                assert_eq!(wait(owner, 100, &[]).unwrap(), list);
                assert!(pending(owner + 1, 100).unwrap().reviews.is_empty());
            });

        let decision = yuosd_client::system_review::ReviewDecision {
            id: phone.into(),
            revision: get(owner, phone).unwrap().revision,
            action: ReviewAction::ConfirmPhone,
            choices: Vec::new(),
        };
        let decided = phone_approvals::decide(owner, &decision).unwrap();
        assert_eq!(decided.status, ReviewStatus::Completed);
        assert!(std::fs::read_to_string(&file).unwrap().contains("completed"));
    });
}
