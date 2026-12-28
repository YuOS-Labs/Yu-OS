use super::*;
use axum::body::{to_bytes, Body};
use axum::http::Request;
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const HELLO: &[u8] = b"hello\n";
const HELLO_SHA256: &str = "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03";
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// A made-up owner home, removed on drop.
struct TestHome(tempfile::TempDir);

impl TestHome {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn write(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.0.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    /// Sends one query through the real extractor and handler, so the tests do
    /// not depend on the handlers' Rust return types.
    async fn get(&self, route: &str, query: &[(&str, &str)]) -> (StatusCode, Bytes) {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(query)
            .finish();
        let request = Request::get(format!("{route}?{query}"))
            .body(Body::empty())
            .unwrap();
        let app = axum::Router::new()
            .route("/file", axum::routing::get(file_read))
            .route("/file/stat", axum::routing::get(file_stat));
        let response =
            crate::paths::with_home_override(self.0.path().to_path_buf(), app.oneshot(request))
                .await
                .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 2 * MAX_CHUNK).await.unwrap();
        (status, body)
    }

    async fn stat(&self, path: &Path) -> (StatusCode, Bytes) {
        self.get("/file/stat", &[("path", path.to_str().unwrap()), ("digest", "1")])
            .await
    }

    /// Has the computer hash the file, as a phone does before reading.
    async fn prepare(&self, path: &Path) -> Value {
        let (status, body) = self.stat(path).await;
        assert_eq!(status, StatusCode::OK);
        parse(&body)
    }

    async fn read(
        &self,
        path: &Path,
        offset: u64,
        length: u64,
        sha256: &str,
    ) -> (StatusCode, Bytes) {
        self.get(
            "/file",
            &[
                ("path", path.to_str().unwrap()),
                ("offset", &offset.to_string()),
                ("length", &length.to_string()),
                ("sha256", sha256),
            ],
        )
        .await
    }
}

fn parse(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap()
}

fn sha256(content: &[u8]) -> String {
    hex::encode(Sha256::digest(content))
}

#[track_caller]
fn assert_version_mismatch((status, body): (StatusCode, Bytes)) {
    assert_eq!(status, StatusCode::UPGRADE_REQUIRED);
    assert_eq!(
        parse(&body),
        json!({"code": "version_mismatch", "error": "请更新手机上的 Yu"})
    );
}

#[track_caller]
fn assert_error((status, body): (StatusCode, Bytes), expected: StatusCode) -> Value {
    assert_eq!(status, expected);
    let body = parse(&body);
    assert!(body["error"].is_string(), "missing error text: {body}");
    assert!(body["code"].is_string(), "missing error code: {body}");
    body
}

#[track_caller]
fn assert_file_changed(response: (StatusCode, Bytes)) {
    assert_eq!(
        assert_error(response, StatusCode::CONFLICT)["code"],
        "file_changed"
    );
}

// --- Holds before and after F-21 ---

#[tokio::test]
async fn stat_reports_name_size_time_and_path() {
    let home = TestHome::new();
    let path = home.write("Documents/报告 1.txt", HELLO);
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();

    let stat = home.prepare(&path).await;

    assert_eq!(stat["name"], "报告 1.txt");
    assert_eq!(stat["size"], 6);
    assert_eq!(stat["modified"], 1_700_000_000);
    assert_eq!(stat["path"], json!(std::fs::canonicalize(&path).unwrap()));
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_is_reported_and_read_as_its_real_file() {
    let home = TestHome::new();
    let path = home.write("real.txt", HELLO);
    let link = home.0.path().join("link.txt");
    std::os::unix::fs::symlink(&path, &link).unwrap();

    let real = std::fs::canonicalize(&path).unwrap();
    assert_eq!(home.prepare(&link).await["path"], json!(real));

    let (status, body) = home.read(&real, 0, 6, HELLO_SHA256).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], HELLO);
}

#[tokio::test]
async fn a_resumed_read_returns_only_the_remaining_bytes() {
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);
    home.prepare(&path).await;

    let (status, body) = home.read(&path, 3, 1024 * 1024, HELLO_SHA256).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], b"lo\n");
}

#[tokio::test]
async fn ranges_up_to_the_limit_rebuild_the_file() {
    let home = TestHome::new();
    let content: Vec<u8> = (0..MAX_CHUNK + 1).map(|n| (n % 251) as u8).collect();
    let path = home.write("large.bin", &content);
    let digest = sha256(&content);
    home.prepare(&path).await;

    for length in [1024 * 1024, MAX_CHUNK] {
        let mut received = Vec::new();
        while received.len() < content.len() {
            let offset = received.len();
            let (status, body) = home
                .read(&path, offset as u64, length as u64, &digest)
                .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(body.len(), length.min(content.len() - offset));
            received.extend_from_slice(&body);
        }
        assert!(received == content, "the ranges differ from the file");
    }

    let (status, body) = home.read(&path, MAX_CHUNK as u64, 1, &digest).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], &content[MAX_CHUNK..]);
}

#[tokio::test]
async fn only_visible_home_files_are_available() {
    let home = TestHome::new();
    let elsewhere = TestHome::new();
    let missing = home.0.path().join("missing.txt");
    for (path, expected) in [
        (home.write(".hidden/note.txt", HELLO), StatusCode::FORBIDDEN),
        (home.write(".note", HELLO), StatusCode::FORBIDDEN),
        (elsewhere.write("note.txt", HELLO), StatusCode::FORBIDDEN),
        (missing, StatusCode::NOT_FOUND),
        (PathBuf::from("note.txt"), StatusCode::BAD_REQUEST),
        (home.0.path().to_path_buf(), StatusCode::BAD_REQUEST),
    ] {
        let (status, _) = home.stat(&path).await;
        assert_eq!(status, expected, "stat {}", path.display());
        let (status, _) = home.read(&path, 0, 6, HELLO_SHA256).await;
        assert_eq!(status, expected, "read {}", path.display());
    }
}

#[tokio::test]
async fn offsets_and_lengths_must_be_non_negative_integers() {
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);
    home.prepare(&path).await;
    for (offset, length) in [("-1", "6"), ("x", "6"), ("0", "-1"), ("0", "1.5")] {
        let (status, _) = home
            .get(
                "/file",
                &[
                    ("path", path.to_str().unwrap()),
                    ("offset", offset),
                    ("length", length),
                    ("sha256", HELLO_SHA256),
                ],
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "offset={offset} length={length}");
    }
}

// --- Waiting for F-21 ---

#[tokio::test]
#[ignore = "F-21 stat does not return state and sha256 yet"]
async fn stat_returns_the_protocol_digest() {
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);
    let real = std::fs::canonicalize(&path).unwrap();
    let modified = std::fs::metadata(&path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();

    assert_eq!(
        home.prepare(&path).await,
        json!({
            "state": "ready",
            "name": "hello.txt",
            "size": 6,
            "modified": modified,
            "path": real,
            "sha256": HELLO_SHA256,
        })
    );
}

#[tokio::test]
#[ignore = "F-21 stat does not hash an empty file yet"]
async fn an_empty_file_has_the_empty_digest() {
    let home = TestHome::new();
    let path = home.write("empty.txt", b"");

    let stat = home.prepare(&path).await;

    assert_eq!(stat["state"], "ready");
    assert_eq!(stat["size"], 0);
    assert_eq!(stat["sha256"], EMPTY_SHA256);
}

#[tokio::test]
#[ignore = "F-21 an empty file still accepts a read at offset 0"]
async fn an_empty_file_has_no_readable_range() {
    let home = TestHome::new();
    let path = home.write("empty.txt", b"");
    home.prepare(&path).await;

    assert_error(
        home.read(&path, 0, 1, EMPTY_SHA256).await,
        StatusCode::BAD_REQUEST,
    );
}

#[tokio::test]
#[ignore = "F-21 stat does not require digest=1 yet"]
async fn stat_without_digest_one_asks_for_a_phone_update() {
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);
    let path = ("path", path.to_str().unwrap());

    assert_version_mismatch(home.get("/file/stat", &[path]).await);
    assert_version_mismatch(home.get("/file/stat", &[path, ("digest", "0")]).await);
    assert_version_mismatch(home.get("/file/stat", &[path, ("digest", "2")]).await);
}

#[tokio::test]
#[ignore = "F-21 read does not require sha256 yet"]
async fn read_without_sha256_asks_for_a_phone_update() {
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);
    home.prepare(&path).await;

    assert_version_mismatch(
        home.get(
            "/file",
            &[
                ("path", path.to_str().unwrap()),
                ("offset", "0"),
                ("length", "6"),
            ],
        )
        .await,
    );
}

#[tokio::test]
#[ignore = "F-21 read does not check for a cached digest yet"]
async fn read_before_stat_reports_a_changed_file() {
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);

    assert_file_changed(home.read(&path, 0, 6, HELLO_SHA256).await);
}

#[tokio::test]
#[ignore = "F-21 read does not compare the expected digest yet"]
async fn read_with_another_digest_reports_a_changed_file() {
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);
    home.prepare(&path).await;

    assert_file_changed(home.read(&path, 0, 6, &sha256(b"other\n")).await);
}

/// Status-change times advance with the kernel tick, so repeat a change until
/// it is visible; otherwise a fast test could change the file within one tick.
#[cfg(unix)]
fn change_until_visible(path: &Path, change: impl Fn()) {
    use std::os::unix::fs::MetadataExt;
    let changed_at = || {
        let meta = std::fs::metadata(path).unwrap();
        (meta.ctime(), meta.ctime_nsec())
    };
    let before = changed_at();
    for _ in 0..200 {
        change();
        if changed_at() != before {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the status-change time did not advance");
}

/// Resuming with the old digest must fail; a new stat allows the new content.
#[cfg(unix)]
async fn assert_same_size_change_is_detected(change: impl Fn(&Path, &[u8])) {
    const CHANGED: &[u8] = b"HELLO\n";
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);
    home.prepare(&path).await;
    let (status, first) = home.read(&path, 0, 3, HELLO_SHA256).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&first[..], b"hel");

    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    change_until_visible(&path, || {
        change(&path, CHANGED);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    });
    let meta = std::fs::metadata(&path).unwrap();
    assert_eq!(meta.len(), HELLO.len() as u64);
    assert_eq!(meta.modified().unwrap(), modified);

    assert_file_changed(home.read(&path, 3, 3, HELLO_SHA256).await);

    let digest = sha256(CHANGED);
    assert_eq!(home.prepare(&path).await["sha256"], json!(digest));
    assert_file_changed(home.read(&path, 3, 3, HELLO_SHA256).await);
    let (status, body) = home.read(&path, 0, 6, &digest).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], CHANGED);
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "F-21 read does not detect a same-size rewrite yet"]
async fn a_same_size_rewrite_with_the_old_time_is_detected() {
    assert_same_size_change_is_detected(|path, content| {
        std::fs::write(path, content).unwrap();
    })
    .await;
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "F-21 read does not detect a same-size replacement yet"]
async fn a_same_size_replacement_with_the_old_time_is_detected() {
    assert_same_size_change_is_detected(|path, content| {
        let next = path.with_extension("next");
        std::fs::write(&next, content).unwrap();
        std::fs::rename(&next, path).unwrap();
    })
    .await;
}

#[tokio::test]
#[ignore = "F-21 read does not reject lengths outside 1 byte to 2 MiB yet"]
async fn lengths_outside_the_limit_are_rejected() {
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);
    home.prepare(&path).await;

    for length in [0, MAX_CHUNK as u64 + 1] {
        assert_error(
            home.read(&path, 0, length, HELLO_SHA256).await,
            StatusCode::BAD_REQUEST,
        );
    }
}

#[tokio::test]
#[ignore = "F-21 read does not reject offsets at or past the end yet"]
async fn offsets_at_or_past_the_end_are_rejected() {
    let home = TestHome::new();
    let path = home.write("hello.txt", HELLO);
    home.prepare(&path).await;

    for offset in [6, 7, u64::MAX] {
        assert_error(
            home.read(&path, offset, 1, HELLO_SHA256).await,
            StatusCode::BAD_REQUEST,
        );
    }
}
