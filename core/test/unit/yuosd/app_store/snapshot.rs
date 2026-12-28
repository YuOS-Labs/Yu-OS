use super::*;
use std::fs;

#[test]
fn receipts_match_a_package_named_with_its_architecture() {
    assert_eq!(base_name("yuos-app-demo:amd64"), "yuos-app-demo");
    assert_eq!(base_name("yuos-app-demo"), "yuos-app-demo");
}

#[test]
fn removal_chooses_one_source_before_changing_any_app() {
    let residual = (Some("deinstall ok config-files".to_string()), true);
    for purge in [false, true] {
        assert_eq!(snapshot_only(std::slice::from_ref(&residual), purge), Ok(!purge));
        assert_eq!(snapshot_only(&[(None, false)], purge), Ok(false));
        let absent = (Some("purge ok not-installed".into()), true);
        assert_eq!(snapshot_only(&[(None, true), absent], purge), Ok(true));
        let mixed = snapshot_only(&[residual.clone(), (None, true)], purge);
        if purge {
            assert!(mixed.unwrap_err().contains("separately"));
        } else {
            assert_eq!(mixed, Ok(true));
        }
        for state in [
            "ok installed", "reinstreq half-installed", "ok unpacked", "ok half-configured",
            "ok triggers-awaited", "ok triggers-pending",
        ] {
            for receipt in [false, true] {
                let deb = (Some(format!("install {state}")), receipt);
                assert_eq!(snapshot_only(&[deb.clone(), deb.clone()], purge), Ok(false));
                assert!(snapshot_only(&[deb.clone(), (None, true)], purge).is_err());
                assert!(snapshot_only(&[(None, true), deb.clone()], purge).is_err());
                let mixed = snapshot_only(&[deb, residual.clone()], purge);
                if purge {
                    assert_eq!(mixed, Ok(false));
                } else {
                    assert!(mixed.is_err());
                }
            }
        }
    }
}

fn fixture(root: &Path) -> (Receipt, PathBuf, PathBuf) {
    let file = root.join("launcher");
    let path = root.join("demo.json");
    let receipt = Receipt {
        app_id: "demo".into(),
        package: "yuos-app-demo".into(),
        release_version: "1".into(),
        app_version: "1".into(),
        content_digest: "ab".repeat(32),
        synced_files: vec![file.clone()],
    };
    fs::write(&file, "original").unwrap();
    fs::write(&path, serde_json::to_vec(&receipt).unwrap()).unwrap();
    (receipt, path, file)
}

#[tokio::test]
async fn overlay_waits_for_verified_removal_and_checks_current_ownership() {
    for case in ["failed", "removed", "replaced", "owned", "unreadable"] {
        let dir = tempfile::tempdir().unwrap();
        let (_, receipt, file) = fixture(dir.path());
        let plan = overlay::plan("request", &receipt, &[dir.path()], &|_| Ok(false)).unwrap();
        assert!(receipt.exists() && file.exists());
        if case == "replaced" {
            fs::write(&file, "replacement").unwrap();
        }
        let verified = if case == "failed" {
            Err("APT failed".into())
        } else {
            Ok(json!({"status":"applied", "confirmed":true}))
        };
        let result = finish_with(verified, vec![plan], move |plan| {
            assert_ne!(case, "failed");
            let path = &plan.receipt.path;
            overlay::run(plan, path, &[path.parent().unwrap()], &|_| match case {
                "owned" => Ok(true),
                "unreadable" => Err("fixture".into()),
                _ => Ok(false),
            })
        }).await;
        if case == "failed" {
            assert_eq!(result.unwrap_err(), "APT failed");
        } else {
            let completion = result.unwrap();
            assert_eq!(completion["status"], "applied");
            assert_eq!(completion["confirmed"], true);
            assert_eq!(completion.get("snapshot_cleanup").is_some(), case != "removed");
        }
        assert_eq!(receipt.exists(), case != "removed");
        assert_eq!(file.exists(), case != "removed");
        if case == "replaced" {
            assert_eq!(fs::read_to_string(file).unwrap(), "replacement");
        }
    }
}

#[test]
fn snapshot_removal_stops_at_first_error_and_deletes_receipt_last() {
    let dir = tempfile::tempdir().unwrap();
    let (mut receipt, path, file) = fixture(dir.path());
    let blocked = dir.path().join("directory");
    fs::create_dir(&blocked).unwrap();
    receipt.synced_files.insert(0, blocked.clone());
    assert!(remove_files(&receipt, dir.path(), &path).is_err());
    assert!(path.exists() && file.exists());
    fs::remove_dir(blocked).unwrap();
    remove_files(&receipt, dir.path(), &path).unwrap();
    assert!(!path.exists() && !file.exists());
    remove_files(&receipt, dir.path(), &path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(remove_files(&receipt, dir.path(), &path).is_err());
}
