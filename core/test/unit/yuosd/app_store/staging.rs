#[tokio::test]
async fn staging_belongs_to_one_request() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("stage");
    let other = root.join("other");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(&other, "prior").unwrap();
    let result: Result<(), String> = super::with_staging(&root, async {
        panic!("existing directory reused");
    })
    .await;
    assert!(result.is_err());
    assert_eq!(std::fs::read(&other).unwrap(), b"prior");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    assert!(super::with_staging(&link, async { Ok(()) }).await.is_err());
    assert!(link.is_symlink());
    assert_eq!(std::fs::read(&other).unwrap(), b"prior");
}

#[tokio::test]
async fn staging_cleans_only_after_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("stage");
    let cache = root.join("archives");
    let result = super::with_staging(&root, async {
        std::fs::create_dir(&cache).unwrap();
        std::fs::write(cache.join("example"), "partial").unwrap();
        Err::<(), _>("planning failed".to_string())
    })
    .await;
    assert!(result.unwrap_err().contains("planning failed"));
    assert!(!root.exists());
    let result = super::with_staging(&root, async {
        std::fs::create_dir(&cache).unwrap();
        Ok(42)
    })
    .await;
    assert_eq!(result.unwrap(), 42);
    assert!(cache.is_dir());
}
