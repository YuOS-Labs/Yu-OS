use super::*;

fn fixture(dir: &tempfile::TempDir, name: &str) -> Revision {
    let path = dir.path().join(name);
    std::fs::write(&path, b"hello").unwrap();
    Revision::open(&path).unwrap().1
}

#[tokio::test(start_paused = true)]
async fn timeout_reports_progress_and_poll_joins_worker() {
    let dir = tempfile::tempdir().unwrap();
    let key = fixture(&dir, "one");
    let downloads = Arc::new(Downloads::default());
    let (release, wait) = std::sync::mpsc::channel();
    let mut rx = downloads.start_with(key.clone(), move || wait.recv_timeout(Duration::from_secs(10)).unwrap()).unwrap();
    rx.wait_for(|s| matches!(s, Status::Hashing { hashed: 5, .. })).await.unwrap();
    let start = tokio::time::Instant::now();
    let pending = tokio::spawn(response(rx));
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(4999)).await;
    tokio::task::yield_now().await;
    assert!(!pending.is_finished());
    tokio::time::advance(Duration::from_millis(1)).await;
    let pending = pending.await.unwrap().unwrap();
    assert_eq!(start.elapsed(), Duration::from_secs(5));
    assert_eq!(pending.status(), StatusCode::ACCEPTED);
    let bytes = axum::body::to_bytes(pending.into_body(), 1024).await.unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"state": "hashing", "size": 5, "hashed": 5}));
    let mut poll = downloads.start_with(key.clone(), || panic!("duplicate hash")).unwrap();
    release.send(()).unwrap();
    poll.wait_for(|s| matches!(s, Status::Done(_))).await.unwrap();
    let ready = response(poll).await.unwrap();
    assert_eq!(ready.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(ready.into_body(), 1024).await.unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(),
        key.ready(&hex::encode(Sha256::digest(b"hello"))));
}

#[tokio::test]
async fn only_two_workers_can_hash_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let downloads = Arc::new(Downloads::default());
    let (entered, mut events) = tokio::sync::mpsc::unbounded_channel();
    let mut workers = Vec::new();
    for name in ["one", "two", "three"] {
        let (release, wait) = std::sync::mpsc::channel();
        let entered = entered.clone();
        let rx = downloads.start_with(fixture(&dir, name), move || {
            entered.send(name).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        }).unwrap();
        workers.push((release, rx));
    }
    events.recv().await.unwrap();
    events.recv().await.unwrap();
    assert_eq!(downloads.slots.available_permits(), 0);
    assert!(events.try_recv().is_err());
    for (release, _) in &workers { release.send(()).unwrap(); }
    events.recv().await.unwrap();
    for (_, rx) in workers {
        assert_eq!(response(rx).await.unwrap().status(), StatusCode::OK);
    }
}

#[test]
fn full_revision_is_required_and_only_64_results_survive() {
    let dir = tempfile::tempdir().unwrap();
    let key = fixture(&dir, "first");
    let mut cache = Cache::default();
    cache.insert(key.clone(), "digest".into());
    for vary in [
        (|k: &mut Revision| k.path.push("other")) as fn(&mut Revision),
        |k| k.dev ^= 1, |k| k.ino ^= 1, |k| k.size ^= 1,
        |k| k.mtime.0 ^= 1, |k| k.mtime.1 ^= 1,
        |k| k.ctime.0 ^= 1, |k| k.ctime.1 ^= 1,
    ] {
        let mut other = key.clone();
        vary(&mut other);
        assert!(cache.digest(&other).is_none());
    }
    for i in 1..64 {
        cache.insert(fixture(&dir, &i.to_string()), "digest".into());
    }
    assert_eq!(cache.digest(&key), Some("digest"));
    cache.insert(fixture(&dir, "last"), "digest".into());
    assert_eq!(cache.ready.len(), 64);
    assert!(cache.digest(&key).is_none());
}

#[test]
fn changed_hash_restarts_once_and_never_returns_an_unstable_result() {
    let dir = tempfile::tempdir().unwrap();
    let key = fixture(&dir, "one");
    let (tx, _) = watch::channel(Status::Hashing {size: 5, hashed: 0});
    let mut calls = 0;
    let (revision, digest) = hash(&key.path, &tx, || {
        calls += 1;
        if calls == 1 { std::fs::write(&key.path, b"new").unwrap(); }
    }).unwrap();
    assert_eq!(calls, 2);
    assert_eq!(revision.size, 3);
    assert_eq!(digest, hex::encode(Sha256::digest(b"new")));
    let err = hash(&key.path, &tx, || {
        calls += 1;
        std::fs::write(&key.path, vec![1;calls + 1]).unwrap();
    }).unwrap_err();
    assert_eq!(calls, 4);
    assert_eq!(err.0, StatusCode::CONFLICT);
    assert_eq!(err.1["code"], "file_changed");
}

#[test]
fn empty_cache_or_change_during_read_rejects_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let key = fixture(&dir, "one");
    let downloads = Downloads::default();
    let digest = hex::encode(Sha256::digest(b"hello"));
    downloads.cache.lock().unwrap().insert(key.clone(), digest.clone());
    let read = || read_range(&downloads, &key.path, 0, 2, &digest, || {});
    assert_eq!(read().unwrap(), b"he");
    downloads.cache.lock().unwrap().ready.clear();
    assert_eq!(read().unwrap_err().1["code"], "file_changed");
    downloads.cache.lock().unwrap().insert(key.clone(), digest.clone());
    let err = read_range(&downloads, &key.path, 0, 2, &digest, || {
        std::fs::write(&key.path, b"changed").unwrap();
    }).unwrap_err();
    assert_eq!(err.0, StatusCode::CONFLICT);
    assert_eq!(err.1["code"], "file_changed");
}

#[test]
fn size_must_be_a_safe_integer() {
    assert_eq!(check_size(9_007_199_254_740_991).unwrap(), 9_007_199_254_740_991);
    assert_eq!(check_size(9_007_199_254_740_992).unwrap_err().1["code"], "file_too_large");
}
