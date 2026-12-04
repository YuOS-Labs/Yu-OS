use super::*;

#[test]
fn owner_model_directory_requires_every_catalog_file() {
    let home = tempfile::tempdir().expect("home");
    let entry = find("qwen3-asr-1.7b").expect("catalog entry");
    let dir = home
        .path()
        .join(".local/share/yuos/models")
        .join(entry.id)
        .join(entry.version);
    fs::create_dir_all(&dir).expect("model directory");

    assert!(user_installed_dir(home.path(), entry).is_none());
    for file in entry.files {
        fs::write(dir.join(file.filename), b"").expect("model file");
    }

    assert_eq!(user_installed_dir(home.path(), entry), Some(dir));
}

#[test]
fn owner_model_status_is_installed_but_not_system_managed() {
    let home = tempfile::tempdir().expect("home");
    let entry = find("qwen3-asr-1.7b").expect("catalog entry");
    let dir = home
        .path()
        .join(".local/share/yuos/models")
        .join(entry.id)
        .join(entry.version);
    fs::create_dir_all(&dir).expect("model directory");
    for file in entry.files {
        fs::write(dir.join(file.filename), b"").expect("model file");
    }

    let state = status_json_for_owner_home(Some(home.path()));
    let model = state["models"]
        .as_array()
        .expect("models")
        .iter()
        .find(|model| model["id"] == entry.id)
        .expect("ASR model");
    assert_eq!(model["installed"], true);
    assert_eq!(model["managed"], false);
}
