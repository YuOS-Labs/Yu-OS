use crate::yuosd::package_transactions::backend::{Plan, check_hook};

fn hook_plan(actions: &[Action]) -> Plan {
    serde_json::from_value(serde_json::json!({
        "delivery": {"digest": "1".repeat(64), "status_sha256": "2".repeat(64), "packages": [],
            "reviews": [], "affected_apps": [], "hook_consumed": false},
        "actions": actions, "removed_apps": [], "baseline": null
    }))
    .unwrap()
}

fn hook_lines(rows: &[&str]) -> Vec<String> {
    ["VERSION 3", "APT::Fixture=1", ""]
        .iter()
        .chain(rows)
        .map(|row| row.to_string())
        .collect()
}

fn installed(package: &str) -> Action {
    Action {
        old_version: Some("1".into()),
        old_architecture: Some("amd64".into()),
        query: package.into(),
        purge: false,
        ..remove(package)
    }
}

const RESIDUAL: &str = "yuos-desktop - - none = - - none **REMOVE**";
const EDITOR: &str = "editor 1 amd64 none > - - none **REMOVE**";
const HELIUM: &str = "helium-bin 1 amd64 none > - - none **REMOVE**";

async fn hook_error(actions: &[Action], rows: &[&str], mark: &str) -> String {
    let archives = std::path::Path::new("/nonexistent");
    check_hook(&hook_plan(actions), &hook_lines(rows), archives, || async {
        Ok(snapshot(mark))
    })
    .await
    .unwrap_err()
}

#[tokio::test]
async fn hook_keeps_the_approved_purge_intent() {
    let archives = std::path::Path::new("/nonexistent");
    let reads = std::cell::Cell::new(0);
    // The row says neither purge nor which architecture; only the plan does.
    let plan = hook_plan(&[remove("yuos-desktop"), installed("editor")]);
    for rows in [[RESIDUAL, EDITOR], [EDITOR, RESIDUAL]] {
        check_hook(&plan, &hook_lines(&rows), archives, || {
            reads.set(reads.get() + 1);
            async { Ok(snapshot("retired")) }
        })
        .await
        .unwrap();
    }
    assert_eq!(reads.get(), 2);

    let plain = Action {
        purge: false,
        ..remove("yuos-desktop")
    };
    let other = Action {
        query: "yuos-desktop:arm64".into(),
        ..remove("yuos-desktop")
    };
    for action in [plain, other] {
        let error = hook_error(&[action], &[RESIDUAL], "retired").await;
        assert!(error.starts_with("PROTECTED_DEPENDENCY:"), "{error}");
    }
}

#[tokio::test]
async fn hook_uses_the_state_observed_now() {
    let archives = std::path::Path::new("/nonexistent");
    // The same approved plan is refused once the component is expected again or unknown.
    for (mark, code) in [
        ("missing", "PROTECTED_DEPENDENCY:"),
        ("unknown", "PROTECTION_UNKNOWN:"),
    ] {
        let error = hook_error(&[installed("helium-bin")], &[HELIUM], mark).await;
        assert!(error.starts_with(code), "{error}");
    }
    let plan = hook_plan(&[installed("editor")]);
    let error = check_hook(&plan, &hook_lines(&[EDITOR]), archives, || async {
        Err("/private/test".into())
    })
    .await
    .unwrap_err();
    assert!(error.starts_with("PROTECTION_UNKNOWN:"));
    assert!(!error.contains("/private"));
    check_hook(&plan, &hook_lines(&[EDITOR]), archives, || async {
        Ok(snapshot("missing"))
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn hook_compares_the_plan_before_it_observes() {
    let archives = std::path::Path::new("/nonexistent");
    let plan = hook_plan(&[installed("editor")]);
    let desktop = "yuos-desktop 1 amd64 none > - - none **REMOVE**";
    for (rows, expected) in [
        (vec![EDITOR, desktop], "PROTECTED_DEPENDENCY:"),
        (vec![desktop, EDITOR], "PROTECTED_DEPENDENCY:"),
        (vec![EDITOR, HELIUM], "APT changed the reviewed"),
        (
            vec![EDITOR, EDITOR],
            "APT supplied an unreviewed or duplicate removal",
        ),
        (vec![], "APT omitted a concrete reviewed"),
        (
            vec!["editor 1 amd64 none > - - none **CONFIGURE**"],
            "APT supplied an unreviewed configure",
        ),
        (
            vec!["editor 1 arm64 none > - - none **REMOVE**"],
            "APT changed the reviewed",
        ),
    ] {
        let error = check_hook(&plan, &hook_lines(&rows), archives, || async {
            panic!("observed for a changed plan")
        })
        .await
        .unwrap_err();
        assert!(error.starts_with(expected), "{rows:?}: {error}");
    }
}

#[tokio::test]
async fn hook_replays_recorded_cases() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/app_lifecycle/hook_cases.json"
    )))
    .unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 11);
    for case in cases {
        let text = |value: &serde_json::Value| value.as_str().unwrap().to_string();
        let actions: Vec<_> = case["approved"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| Action {
                old_version: Some(text(&row["version"])),
                old_architecture: Some(text(&row["arch"])),
                ..installed(&text(&row["package"]))
            })
            .collect();
        let lines: Vec<_> = case["lines"].as_array().unwrap().iter().map(text).collect();
        let archives = std::path::Path::new("/nonexistent");
        let result = check_hook(&hook_plan(&actions), &lines, archives, || async {
            Ok(snapshot("retired"))
        })
        .await;
        assert_eq!(result.is_ok(), case["allow"], "{}: {result:?}", case["id"]);
    }
}

#[tokio::test]
async fn hook_binds_every_unpack_to_its_archive() {
    // An archive must be a protected Root file, so a file of the system stands in for one.
    let archives = std::path::Path::new("/usr/lib");
    let content = std::fs::read(archives.join("os-release")).unwrap();
    let archive = |size: usize, sha256: String| {
        let action = Action {
            version: Some("2".into()),
            architecture: Some("amd64".into()),
            ..installed("editor")
        };
        let mut plan = hook_plan(&[action]);
        plan.delivery.packages = serde_json::from_value(serde_json::json!([{
            "file": "os-release", "size": size, "sha256": sha256, "inventory": null,
            "identity": {"package": "editor", "version": "2", "architecture": "amd64"}
        }]))
        .unwrap();
        plan
    };
    let digest = crate::crypto::sha256_hex(&content);
    let plan = archive(content.len(), digest.clone());
    let row = |target: &str| format!("editor 1 amd64 none < 2 amd64 none {target}");
    let unpack = row("/usr/lib/os-release");
    let configure = row("**CONFIGURE**");
    let read = || async { panic!("observed a plan without removals") };

    let rows = [&*unpack, &*configure, &*configure];
    check_hook(&plan, &hook_lines(&rows), archives, read)
        .await
        .unwrap();
    let mut unbound = archive(content.len(), digest.clone());
    unbound.delivery.packages[0].identity.version = "3".into();
    let same_bytes = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(same_bytes.path(), &content).unwrap();
    let elsewhere = row(same_bytes.path().to_str().unwrap());
    for (plan, rows, expected) in [
        (&plan, vec![&*elsewhere], "APT substituted bytes"),
        (
            &archive(content.len() + 1, digest),
            vec![&*unpack],
            "APT substituted bytes",
        ),
        (
            &archive(content.len(), "0".repeat(64)),
            vec![&*unpack],
            "APT substituted bytes",
        ),
        (&unbound, vec![&*unpack], "APT unpack has no authenticated"),
        (
            &plan,
            vec![&*unpack, &*unpack],
            "APT supplied an unreviewed or duplicate unpack",
        ),
        (&plan, vec![&*configure], "APT omitted a concrete reviewed"),
    ] {
        let error = check_hook(plan, &hook_lines(&rows), archives, read)
            .await
            .unwrap_err();
        assert!(error.starts_with(expected), "{rows:?}: {error}");
    }
}
