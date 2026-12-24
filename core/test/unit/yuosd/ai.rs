use super::*;
use crate::caps::Verb;
use crate::test_env::TestEnvVarGuard;
use serde_json::json;

#[tokio::test]
async fn broker_created_ai_ledger_is_private_and_accessible_to_its_owner() {
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("requires root for owner filesystem credentials");
        return;
    }
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let _lock = crate::test_env::lock_env();
    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let _data = TestEnvVarGuard::set("YUOS_DATA_DIR", root.path());
    let uid = 65534;
    crate::paths::with_user_override(uid, root.path().to_path_buf(), async {
        let store = crate::ai::budget::Store::open_for_owner(uid).unwrap();
        drop(store);
        let meta = std::fs::metadata(crate::paths::ai_budget_db_path()).unwrap();
        assert_eq!(meta.uid(), uid);
        assert_eq!(meta.mode() & 0o777, 0o600);
        assert_eq!(unsafe { libc::setfsuid(!0) }, 0);
        let _identity = crate::yuosd::client_identity::FsIdentityGuard::enter(uid).unwrap();
        crate::ai::budget::Store::open().unwrap();
    })
    .await;
}

#[test]
fn missing_gui_model_choice_returns_app_recovery_details_not_a_grant() {
    let error = error_reply(
        "demo",
        gate::AiError::ModelSettingsRequired { app: "demo".into(), verb: Verb::AI_AUDIO_TTS },
    );
    assert!(may_return_without_spend("ai.infer", &Err(error.clone())));
    assert!(!may_return_without_spend("system.desktop.control", &Err(error.clone())));
    assert!(!may_return_without_spend("ai.infer", &Ok(json!({"provider_result":"not authorized"}))));
    let data = error.data.unwrap();
    assert_eq!(data["ai_error"]["code"], "PERMISSION_DENIED");
    assert_eq!(data["ai_error"]["detail"], json!({
        "reason": "model_permission_required", "app_id": "demo",
        "verb": "ai.audio.tts", "settings_page": "applications"
    }));
}
