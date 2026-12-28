use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::ffi::CString;
use std::fmt::Debug;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

const REQUEST: &str = "0123456789abcdef0123456789abcdef";
const APP: &str = "com.example.overlay";
const PACKAGE: &str = "yuos-example";

fn digest(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Identity and content of a regular file or link, read as `Entry` describes
/// them. A link records its target and is never followed.
fn recorded(path: &Path) -> Entry {
    let meta = fs::symlink_metadata(path).unwrap();
    let content = if meta.file_type().is_symlink() {
        Content::Link(fs::read_link(path).unwrap())
    } else {
        Content::File(digest(&fs::read(path).unwrap()))
    };
    Entry {
        path: path.to_path_buf(),
        content,
        dev: meta.dev(),
        ino: meta.ino(),
        changed: (meta.ctime(), meta.ctime_nsec()),
    }
}

/// Bytes of a receipt carrying the fields of `snapshot::Receipt`.
fn receipt_bytes(files: &[PathBuf]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "app_id": APP,
        "package": PACKAGE,
        "release_version": "1.0.0",
        "app_version": "1.0.0",
        "content_digest": "ab".repeat(32),
        "synced_files": files,
    }))
    .unwrap()
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// `owned` answering that no path belongs to a package.
fn nobody() -> impl Fn(&Path) -> Result<bool, String> {
    |_| Ok(false)
}

fn present(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn assert_absent(paths: &[&Path]) {
    for path in paths {
        assert!(!present(path), "{} must be gone", path.display());
    }
}

/// Everything in and under `root`, including `root` itself, as sorted lines.
/// Each line carries the path, type, permissions, device, inode, size, mtime,
/// ctime with nanoseconds, and the bytes of a file or the target of a link.
/// Links are never followed and atime is not read, so taking a snapshot
/// changes nothing a later snapshot could see.
fn snapshot(root: &Path) -> Vec<String> {
    fn walk(path: &Path, root: &Path, lines: &mut Vec<String>) {
        let meta = fs::symlink_metadata(path).unwrap();
        let kind = meta.file_type();
        let (what, size, content) = if kind.is_symlink() {
            (
                "link",
                meta.len(),
                format!("target={:?}", fs::read_link(path).unwrap()),
            )
        } else if kind.is_dir() {
            ("dir", meta.len(), String::new())
        } else if kind.is_file() {
            (
                "file",
                meta.len(),
                format!("{}", digest(&fs::read(path).unwrap())),
            )
        } else if kind.is_socket() {
            ("socket", meta.len(), String::new())
        } else {
            ("other", meta.len(), String::new())
        };
        let relative = path.strip_prefix(root).unwrap();
        let shown = if relative.as_os_str().is_empty() {
            ".".to_string()
        } else {
            format!("{relative:?}")
        };
        lines.push(format!(
            "{shown} {what} mode={:03o} dev={} ino={} size={} mtime={}.{} ctime={}.{} {content}",
            meta.mode() & 0o7777,
            meta.dev(),
            meta.ino(),
            size,
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec(),
        ));
        if kind.is_dir() {
            let mut children: Vec<PathBuf> = fs::read_dir(path)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect();
            children.sort();
            for child in children {
                walk(&child, root, lines);
            }
        }
    }
    let mut lines = Vec::new();
    walk(root, root, &mut lines);
    lines.sort();
    lines
}

/// Changes the mode of `path` again and again until its ctime differs from
/// `before`, and returns the new ctime. Kernel timestamps advance by clock
/// tick, so the nanosecond field does not give nanosecond resolution and two
/// changes within one tick leave the same ctime behind. The wait is bounded.
fn changed_ctime(path: &Path, before: (i64, i64)) -> (i64, i64) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut mode = 0o600;
    loop {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        let now = recorded(path).changed;
        if now != before {
            return now;
        }
        assert!(
            Instant::now() < deadline,
            "ctime of {} stayed the same for ten seconds",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(5));
        mode = if mode == 0o600 { 0o640 } else { 0o600 };
    }
}

/// Makes a directory writable again when a test ends, however it ends.
struct Restore(PathBuf);

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// A private tree: the overlay root `share` and, beside it under `installed`,
/// the receipt. Nothing lies on a system path.
struct Site {
    _dir: tempfile::TempDir,
    base: PathBuf,
    share: PathBuf,
    receipt: PathBuf,
}

impl Site {
    fn create() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let share = base.join("share");
        fs::create_dir_all(&share).unwrap();
        let receipt = base.join("installed").join(format!("{APP}.json"));
        Self {
            _dir: dir,
            base,
            share,
            receipt,
        }
    }

    /// Writes or rewrites the receipt so that it lists `files`.
    fn write_receipt(&self, files: &[PathBuf]) {
        write(&self.receipt, &receipt_bytes(files));
    }

    fn roots(&self) -> [&Path; 1] {
        [self.share.as_path()]
    }

    /// `plan` for this receipt under `share`.
    fn plan(&self, owned: &dyn Fn(&Path) -> Result<bool, String>) -> Result<Cleanup, String> {
        plan(REQUEST, &self.receipt, &self.roots(), owned)
    }

    /// `run` for this receipt under `share`.
    fn run(
        &self,
        cleanup: &Cleanup,
        owned: &dyn Fn(&Path) -> Result<bool, String>,
    ) -> Result<Outcome, String> {
        run(cleanup, &self.receipt, &self.roots(), owned)
    }

    /// The whole fixture as it is now.
    fn snapshot(&self) -> Vec<String> {
        snapshot(&self.base)
    }

    /// Nothing in the fixture may differ from `before`: no file, link,
    /// directory, receipt or permission added, removed, rewritten or rebuilt.
    fn assert_unchanged(&self, before: &[String], what: &str) {
        let after = self.snapshot();
        for line in &after {
            if !before.contains(line) {
                eprintln!("{what} produced: {line}");
            }
        }
        for line in before {
            if !after.contains(line) {
                eprintln!("{what} removed:  {line}");
            }
        }
        assert_eq!(after, before, "{what} must change nothing in the fixture");
    }

    /// Runs `call` and requires that it leaves the whole fixture exactly as it
    /// found it.
    fn untouched<T>(&self, what: &str, call: impl FnOnce(&Self) -> T) -> T {
        let before = self.snapshot();
        let result = call(self);
        self.assert_unchanged(&before, what);
        result
    }
}

/// A planned removal of `a/first` and `b/last`, in that order, with an
/// unlisted neighbour beside each of them.
struct Pair {
    site: Site,
    cleanup: Cleanup,
    first: PathBuf,
    last: PathBuf,
}

fn planned_pair() -> Pair {
    let site = Site::create();
    let first = site.share.join("a/first");
    let last = site.share.join("b/last");
    write(&first, b"first");
    write(&last, b"last");
    write(&site.share.join("a/neighbour"), b"unlisted");
    write(&site.share.join("b/neighbour"), b"unlisted");
    site.write_receipt(&[last.clone(), first.clone()]);
    let cleanup = site.plan(&nobody()).expect("the receipt must plan");
    assert_eq!(cleanup.files, vec![recorded(&first), recorded(&last)]);
    Pair {
        site,
        cleanup,
        first,
        last,
    }
}

impl Pair {
    fn neighbour(&self, folder: &str) -> Vec<u8> {
        fs::read(self.site.share.join(folder).join("neighbour")).unwrap()
    }

    /// The plan with its file list replaced by entry `keep` alone, whose path
    /// becomes `path`. Everything else is as planned, so no other path can be
    /// refused first.
    fn listing_only(&self, keep: usize, path: PathBuf) -> Cleanup {
        let mut single = self.cleanup.clone();
        let mut entry = single.files[keep].clone();
        entry.path = path;
        single.files = vec![entry];
        single
    }

    /// `run` on this list must answer `Superseded` and leave the whole fixture,
    /// receipt and neighbours included, exactly as it is.
    fn assert_superseded(&self) {
        assert_eq!(
            self.site
                .untouched("a superseded run", |site| {
                    site.run(&self.cleanup, &nobody())
                })
                .expect("run must decide"),
            Outcome::Superseded
        );
    }

    /// `run` on `cleanup`, which is not the planned list, must be refused and
    /// leave the whole fixture exactly as it is.
    fn assert_refused(&self, cleanup: &Cleanup, roots: &[&Path]) {
        assert!(
            self.site
                .untouched("a refused run", |site| {
                    run(cleanup, &site.receipt, roots, &nobody())
                })
                .is_err(),
            "{:?} must be refused",
            cleanup
                .files
                .iter()
                .map(|file| &file.path)
                .collect::<Vec<_>>()
        );
    }
}

/// A serialized cleanup must no longer read back once `damage` is applied.
fn rejects(value: &Value, damage: impl FnOnce(&mut Value)) {
    let mut damaged = value.clone();
    damage(&mut damaged);
    let text = damaged.to_string();
    assert!(
        serde_json::from_str::<Cleanup>(&text).is_err(),
        "accepted {text}"
    );
}

#[test]
fn plan_records_identity_and_content_of_the_files_that_remain() {
    let site = Site::create();
    let desktop = site.share.join("applications/a.desktop");
    let icon = site.share.join("icons/z.png");
    let link = site.share.join("link");
    let dangling = site.share.join("dangling");
    let taken = site.share.join("taken");
    write(&desktop, b"[Desktop Entry]\n");
    write(&icon, b"\x89PNG\r\n\x1a\n");
    write(&taken, b"packaged");
    symlink("applications/a.desktop", &link).unwrap();
    symlink("applications/never-installed.desktop", &dangling).unwrap();
    site.write_receipt(&[
        icon.clone(),
        desktop.clone(),
        link.clone(),
        dangling.clone(),
        site.share.join("gone"),
        taken.clone(),
        desktop.clone(),
    ]);
    let packaged = taken.clone();
    let owned = move |path: &Path| -> Result<bool, String> { Ok(path == packaged.as_path()) };
    let cleanup = site
        .untouched("a successful plan", |site| site.plan(&owned))
        .expect("the receipt must plan");
    assert_eq!(cleanup.request_id, REQUEST);
    assert_eq!(cleanup.app_id, APP);
    assert_eq!(cleanup.package, PACKAGE);
    assert_eq!(cleanup.receipt, recorded(&site.receipt));
    // Sorted by path: `applications/a.desktop`, `dangling`, `icons/z.png`, `link`.
    assert_eq!(
        cleanup.files,
        vec![
            recorded(&desktop),
            recorded(&dangling),
            recorded(&icon),
            recorded(&link),
        ]
    );
    assert_eq!(
        cleanup.files[3].content,
        Content::Link(PathBuf::from("applications/a.desktop"))
    );
    // The target of a link is recorded whether or not it resolves to anything.
    assert!(!dangling.exists(), "the dangling link must stay dangling");
    assert_eq!(
        cleanup.files[1].content,
        Content::Link(PathBuf::from("applications/never-installed.desktop"))
    );
    assert_eq!(
        fs::read_link(&dangling).unwrap(),
        PathBuf::from("applications/never-installed.desktop")
    );
}

#[test]
fn plan_refuses_relative_and_parent_paths_and_changes_nothing() {
    let site = Site::create();
    let good = site.share.join("good");
    write(&good, b"good");
    site.write_receipt(&[good.clone()]);
    let cleanup = site
        .untouched("a plan of a conforming receipt", |site| {
            site.plan(&nobody())
        })
        .expect("a conforming receipt must plan");
    assert_eq!(cleanup.files, vec![recorded(&good)]);
    // Each kind of forbidden path, naming a file that exists and one that does
    // not: a rule is broken by the path itself, whether or not anything is there.
    // Relative paths resolve against the working directory, so whether a file
    // of that name exists is not observable here; the rule is the same either way.
    fs::create_dir(site.share.join("sub")).unwrap();
    let variants = [
        (PathBuf::from("share/good"), None),
        (PathBuf::from("share/missing"), None),
        // The first resolves onto the listed file; the others resolve to
        // nothing, since a missing component cannot be walked with `..`.
        (site.share.join("../share/good"), Some(true)),
        // Every component exists here, so the file is found and is the one
        // listed: only the `..` in its path can make the plan fail.
        (site.share.join("sub/../good"), Some(true)),
        (site.share.join("../share/missing"), Some(false)),
        (site.share.join("x/../good"), Some(false)),
        (site.share.join("x/../missing"), Some(false)),
        (site.share.join("missing/../../share/good"), Some(false)),
    ];
    for (bad, exists) in variants {
        if let Some(exists) = exists {
            assert_eq!(bad.exists(), exists, "fixture: {}", bad.display());
        }
        site.write_receipt(&[good.clone(), bad.clone()]);
        let shown = bad.display().to_string();
        assert!(
            site.untouched("a refused plan", |site| site.plan(&nobody()))
                .is_err(),
            "{shown} must be refused"
        );
    }
}

#[test]
fn plan_refuses_a_relative_path_even_beneath_a_relative_root() {
    // `share/good` does lie beneath the root `share` when both are relative, so
    // only the rule for relative paths itself can refuse it.
    let site = Site::create();
    let good = site.share.join("good");
    write(&good, b"good");
    let relative = PathBuf::from("share/good");
    let roots = [Path::new("share")];
    assert!(
        relative.starts_with(roots[0]),
        "fixture: beneath the relative root"
    );
    // Only the relative path is listed, so no other rule can refuse the list first.
    site.write_receipt(&[relative.clone()]);
    assert!(
        site.untouched("a refused plan", |site| {
            plan(REQUEST, &site.receipt, &roots, &nobody())
        })
        .is_err(),
        "a relative path must be refused"
    );
    // A list that is absolute throughout plans under the absolute root.
    site.write_receipt(&[good.clone()]);
    let cleanup = site
        .untouched("a plan under the absolute root", |site| {
            site.plan(&nobody())
        })
        .expect("absolute paths plan");
    assert_eq!(cleanup.files, vec![recorded(&good)]);
    // And the absolute path is refused under the relative root, so the root
    // rule is what refuses it there, not the rule for relative paths.
    site.write_receipt(&[good.clone(), relative.clone()]);
    assert!(
        site.untouched("a refused plan", |site| {
            plan(REQUEST, &site.receipt, &roots, &nobody())
        })
        .is_err(),
        "an absolute path beneath a relative root must be refused"
    );
}

#[test]
fn plan_accepts_any_root_and_refuses_paths_beneath_none() {
    let site = Site::create();
    let bin = site.base.join("bin");
    let good = site.share.join("good");
    let launcher = bin.join("run");
    let outside = site.base.join("elsewhere/bad");
    let outside_missing = site.base.join("elsewhere/missing");
    write(&good, b"good");
    write(&launcher, b"#!/bin/sh\n");
    write(&outside, b"bad");
    let roots = [site.share.as_path(), bin.as_path()];
    site.write_receipt(&[good.clone(), launcher.clone()]);
    let cleanup = site
        .untouched("a plan under two roots", |site| {
            plan(REQUEST, &site.receipt, &roots, &nobody())
        })
        .expect("both roots plan");
    assert_eq!(cleanup.files, vec![recorded(&launcher), recorded(&good)]);
    for outside_path in [&outside, &outside_missing] {
        site.write_receipt(&[good.clone(), launcher.clone(), outside_path.clone()]);
        let shown = outside_path.display().to_string();
        assert!(
            site.untouched("a refused plan", |site| {
                plan(REQUEST, &site.receipt, &roots, &nobody())
            })
            .is_err(),
            "{shown} must be refused"
        );
    }
}

#[test]
fn plan_refuses_a_receipt_that_lists_itself() {
    let site = Site::create();
    let good = site.share.join("good");
    write(&good, b"good");
    let roots = [site.base.as_path()];
    site.write_receipt(&[good.clone()]);
    let cleanup = site
        .untouched("a plan under a wide root", |site| {
            plan(REQUEST, &site.receipt, &roots, &nobody())
        })
        .expect("the receipt lies beneath this root, so the file alone plans");
    assert_eq!(cleanup.files, vec![recorded(&good)]);
    site.write_receipt(&[good.clone(), site.receipt.clone()]);
    assert!(
        site.untouched("a refused plan", |site| {
            plan(REQUEST, &site.receipt, &roots, &nobody())
        })
        .is_err(),
        "the receipt must not be listed as a file"
    );
}

#[test]
fn plan_refuses_paths_reached_through_a_linked_directory() {
    let site = Site::create();
    let good = site.share.join("good");
    let target = site.share.join("real/target");
    let alias = site.share.join("alias");
    write(&good, b"good");
    write(&target, b"target");
    symlink("real", &alias).unwrap();
    site.write_receipt(&[good.clone()]);
    let cleanup = site
        .untouched("a plan of a direct path", |site| site.plan(&nobody()))
        .expect("a direct path must plan");
    assert_eq!(cleanup.files, vec![recorded(&good)]);
    // The same rule for a file that exists behind the link and one that does not.
    for through in [alias.join("target"), alias.join("missing")] {
        site.write_receipt(&[good.clone(), through.clone()]);
        let shown = through.display().to_string();
        assert!(
            site.untouched("a refused plan", |site| site.plan(&nobody()))
                .is_err(),
            "{shown} must be refused"
        );
    }
}

#[test]
fn plan_refuses_directories_and_special_files() {
    let site = Site::create();
    let good = site.share.join("good");
    let folder = site.share.join("folder");
    let socket = site.share.join("socket");
    write(&good, b"good");
    write(&folder.join("inside"), b"inside");
    let _listener = UnixListener::bind(&socket).unwrap();
    site.write_receipt(&[good.clone()]);
    let cleanup = site
        .untouched("a plan of a plain file", |site| site.plan(&nobody()))
        .expect("a plain file must plan");
    assert_eq!(cleanup.files, vec![recorded(&good)]);
    for bad in [&folder, &socket] {
        site.write_receipt(&[good.clone(), bad.to_path_buf()]);
        let shown = bad.display().to_string();
        assert!(
            site.untouched("a refused plan", |site| site.plan(&nobody()))
                .is_err(),
            "{shown} must be refused"
        );
    }
}

#[test]
fn plan_fails_when_the_owner_of_a_file_cannot_be_read() {
    let site = Site::create();
    let good = site.share.join("good");
    let later = site.share.join("later");
    write(&good, b"good");
    write(&later, b"later");
    site.write_receipt(&[good.clone(), later.clone()]);
    let cleanup = site
        .untouched("a plan while dpkg answers", |site| site.plan(&nobody()))
        .expect("plan must work while dpkg answers");
    assert_eq!(cleanup.files, vec![recorded(&good), recorded(&later)]);
    // The owner of any one file may be unreadable, not only of the first.
    for failing_path in [&good, &later] {
        let failing = failing_path.clone();
        let unreadable = move |path: &Path| -> Result<bool, String> {
            if path == failing.as_path() {
                Err("dpkg-query failed".into())
            } else {
                Ok(false)
            }
        };
        assert!(
            site.untouched("a plan whose owner query fails", |site| {
                site.plan(&unreadable)
            })
            .is_err(),
            "one unreadable owner refuses the whole plan"
        );
    }
}

#[test]
fn plan_leaves_out_a_file_that_a_package_owns() {
    let site = Site::create();
    let good = site.share.join("good");
    write(&good, b"good");
    site.write_receipt(&[good.clone()]);
    let listed = site
        .untouched("a plan of an unowned file", |site| site.plan(&nobody()))
        .expect("an unowned file is listed");
    assert_eq!(listed.files, vec![recorded(&good)]);
    let owned = site
        .untouched("a plan of an owned file", |site| {
            site.plan(&|_: &Path| -> Result<bool, String> { Ok(true) })
        })
        .expect("plan must work while dpkg answers");
    assert!(owned.files.is_empty(), "an owned file is not listed");
    assert_eq!(owned.receipt, recorded(&site.receipt));
    assert_eq!(owned.request_id, listed.request_id);
}

#[test]
fn plan_requires_the_receipt_to_be_a_regular_file() {
    let site = Site::create();
    let good = site.share.join("good");
    let elsewhere = site.base.join("installed/elsewhere.json");
    write(&good, b"good");
    write(&elsewhere, &receipt_bytes(&[good.clone()]));
    assert!(
        site.untouched("a plan without a receipt", |site| site.plan(&nobody()))
            .is_err(),
        "no receipt at all"
    );
    symlink("elsewhere.json", &site.receipt).unwrap();
    assert!(
        site.untouched("a plan over a linked receipt", |site| {
            site.plan(&nobody())
        })
        .is_err(),
        "a link standing in for the receipt"
    );
    fs::remove_file(&site.receipt).unwrap();
    fs::create_dir(&site.receipt).unwrap();
    assert!(
        site.untouched("a plan over a directory receipt", |site| {
            site.plan(&nobody())
        })
        .is_err(),
        "a directory standing in for the receipt"
    );
    fs::remove_dir(&site.receipt).unwrap();
    write(&site.receipt, &receipt_bytes(&[good.clone()]));
    let cleanup = site
        .untouched("a plan over a regular receipt", |site| site.plan(&nobody()))
        .expect("the regular receipt plans");
    assert_eq!(cleanup.files, vec![recorded(&good)]);
    assert_eq!(
        fs::read(&elsewhere).unwrap(),
        receipt_bytes(&[good.clone()])
    );
}

#[test]
fn cleanup_round_trips_through_json_and_rejects_unknown_fields() {
    let site = Site::create();
    let first = site.share.join("a/first");
    let link = site.share.join("link");
    write(&first, b"first");
    symlink("a/first", &link).unwrap();
    site.write_receipt(&[first.clone(), link.clone()]);
    let cleanup = site
        .untouched("a plan before serialisation", |site| site.plan(&nobody()))
        .expect("the receipt must plan");
    let text = serde_json::to_string(&cleanup).unwrap();
    assert_eq!(serde_json::from_str::<Cleanup>(&text).unwrap(), cleanup);
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        value["files"][0]["content"]["file"],
        json!(digest(b"first"))
    );
    assert_eq!(value["files"][1]["content"]["link"], json!("a/first"));
    rejects(&value, |damaged| damaged["extra"] = json!(true));
    rejects(&value, |damaged| damaged["receipt"]["extra"] = json!(true));
    rejects(&value, |damaged| damaged["files"][0]["extra"] = json!(true));
    rejects(&value, |damaged| {
        damaged["files"][0]["content"]["file"] = json!({"sha256": digest(b"first")})
    });
    site.write_receipt(&[]);
    let empty = site
        .untouched("a plan of an empty list", |site| site.plan(&nobody()))
        .expect("a receipt without files plans");
    assert!(empty.files.is_empty());
    let text = serde_json::to_string(&empty).unwrap();
    assert_eq!(serde_json::from_str::<Cleanup>(&text).unwrap(), empty);
}

#[test]
fn run_removes_the_listed_files_and_the_receipt_keeping_neighbours() {
    let site = Site::create();
    let one = site.share.join("one");
    let two = site.share.join("sub/two");
    let link = site.share.join("link");
    let keep = site.share.join("keep");
    let keep_too = site.share.join("sub/keep");
    write(&one, b"one");
    write(&two, b"two");
    symlink("one", &link).unwrap();
    site.write_receipt(&[two.clone(), link.clone(), one.clone()]);
    let cleanup = site.plan(&nobody()).expect("the receipt must plan");
    write(&keep, b"unlisted");
    write(&keep_too, b"unlisted too");
    assert_eq!(
        site.run(&cleanup, &nobody()).expect("run must succeed"),
        Outcome::Completed
    );
    assert_absent(&[&one, &two, &link, &site.receipt]);
    assert_eq!(fs::read(&keep).unwrap(), b"unlisted");
    assert_eq!(fs::read(&keep_too).unwrap(), b"unlisted too");
    assert!(site.share.join("sub").is_dir());
}

#[test]
fn run_completes_when_an_earlier_attempt_already_removed_some_files() {
    let pair = planned_pair();
    fs::remove_file(&pair.first).unwrap();
    assert_eq!(
        pair.site
            .run(&pair.cleanup, &nobody())
            .expect("the retry must succeed"),
        Outcome::Completed
    );
    assert_absent(&[&pair.first, &pair.last, &pair.site.receipt]);
    assert_eq!(pair.neighbour("a"), b"unlisted");
    assert_eq!(pair.neighbour("b"), b"unlisted");
}

#[test]
fn run_without_the_receipt_is_completed_only_once_no_file_is_left() {
    let pair = planned_pair();
    fs::remove_file(&pair.site.receipt).unwrap();
    assert_eq!(
        pair.site
            .untouched("a superseded run without the receipt", |site| {
                site.run(&pair.cleanup, &nobody())
            })
            .expect("run must decide"),
        Outcome::Superseded
    );
    fs::remove_file(&pair.first).unwrap();
    assert_eq!(
        pair.site
            .untouched("a superseded run without the receipt", |site| {
                site.run(&pair.cleanup, &nobody())
            })
            .expect("run must decide"),
        Outcome::Superseded
    );
    fs::remove_file(&pair.last).unwrap();
    assert_eq!(
        pair.site
            .untouched("a completed run without effects", |site| {
                site.run(&pair.cleanup, &nobody())
            })
            .expect("run must decide"),
        Outcome::Completed
    );
    assert_eq!(pair.neighbour("a"), b"unlisted");
    assert_eq!(pair.neighbour("b"), b"unlisted");
}

#[test]
fn run_supersedes_when_a_listed_file_content_changed() {
    {
        let pair = planned_pair();
        write(&pair.last, b"edited");
        pair.assert_superseded();
    }
    {
        let pair = planned_pair();
        write(&pair.first, b"edited");
        pair.assert_superseded();
    }
}

#[test]
fn run_supersedes_when_a_file_only_changed_its_ctime() {
    let pair = planned_pair();
    let planned = &pair.cleanup.files[1];
    let before = planned.changed;
    let after = changed_ctime(&pair.last, before);
    let now = recorded(&pair.last);
    assert_eq!(now.changed, after);
    assert_ne!(now.changed, before);
    assert_eq!(now.content, planned.content);
    assert_eq!(now.ino, planned.ino);
    pair.assert_superseded();
}

#[test]
fn run_supersedes_when_the_last_file_was_replaced_by_an_identical_copy() {
    let pair = planned_pair();
    let staged = pair.last.with_file_name(".staged");
    write(&staged, b"last");
    fs::rename(&staged, &pair.last).unwrap();
    let now = recorded(&pair.last);
    assert_eq!(now.content, pair.cleanup.files[1].content);
    assert_ne!(now.ino, pair.cleanup.files[1].ino);
    pair.assert_superseded();
}

#[test]
fn run_supersedes_when_the_receipt_was_replaced_by_an_identical_copy() {
    let pair = planned_pair();
    let staged = pair.site.receipt.with_file_name(".staged.json");
    fs::copy(&pair.site.receipt, &staged).unwrap();
    fs::rename(&staged, &pair.site.receipt).unwrap();
    let now = recorded(&pair.site.receipt);
    assert_eq!(now.content, pair.cleanup.receipt.content);
    assert_ne!(now.ino, pair.cleanup.receipt.ino);
    pair.assert_superseded();
}

/// The plan with one recorded part of one entry changed. Changing the plan is
/// the same as the file on disk having changed in that part. Entry 0 is the
/// receipt, the others are the files in sorted order.
fn altered(cleanup: &Cleanup, entry: usize, part: usize) -> (Cleanup, &'static str) {
    let mut changed = cleanup.clone();
    let target = if entry == 0 {
        &mut changed.receipt
    } else {
        &mut changed.files[entry - 1]
    };
    let name = match part {
        0 => {
            target.dev ^= 1;
            "device"
        }
        1 => {
            // The highest bit: no real filesystem uses it for an inode, so
            // the flipped number can never be the inode of another entry,
            // which run refuses as one inode under two names.
            target.ino ^= 1 << 63;
            "inode"
        }
        2 => {
            target.changed.1 ^= 1;
            "ctime"
        }
        _ => {
            target.content = match &target.content {
                Content::File(hash) => {
                    let flipped = if hash.starts_with('0') { '1' } else { '0' };
                    Content::File(format!("{flipped}{}", &hash[1..]))
                }
                Content::Link(target) => Content::Link(target.with_file_name("elsewhere")),
            };
            "content"
        }
    };
    (changed, name)
}

#[test]
fn run_compares_every_recorded_part_of_the_receipt_and_of_each_file() {
    // Device, inode, ctime and content of the receipt and of every file, each
    // one alone, on files that are otherwise exactly as recorded.
    for (entry, what) in [(0, "receipt"), (1, "first file"), (2, "last file")] {
        for part in 0..4 {
            let pair = planned_pair();
            let (changed, name) = altered(&pair.cleanup, entry, part);
            assert_ne!(changed, pair.cleanup, "fixture: {what} {name} must differ");
            assert_eq!(
                pair.site
                    .untouched("a superseded run", |site| { site.run(&changed, &nobody()) })
                    .unwrap_or_else(|error| panic!("{what} {name}: {error}")),
                Outcome::Superseded,
                "the {name} of the {what} is not compared"
            );
        }
    }
}

#[test]
fn run_supersedes_when_the_receipt_is_no_longer_a_regular_file() {
    let pair = planned_pair();
    let elsewhere = pair.site.base.join("installed/elsewhere.json");
    fs::copy(&pair.site.receipt, &elsewhere).unwrap();
    fs::remove_file(&pair.site.receipt).unwrap();
    symlink("elsewhere.json", &pair.site.receipt).unwrap();
    pair.assert_superseded();
}

#[test]
fn run_supersedes_when_a_file_and_a_link_exchange_types() {
    {
        let pair = planned_pair();
        fs::remove_file(&pair.last).unwrap();
        symlink("../a/first", &pair.last).unwrap();
        pair.assert_superseded();
    }
    {
        let site = Site::create();
        let first = site.share.join("a/first");
        let last = site.share.join("b/last");
        write(&first, b"first");
        fs::create_dir(site.share.join("b")).unwrap();
        symlink("../a/first", &last).unwrap();
        site.write_receipt(&[first.clone(), last.clone()]);
        let cleanup = site.plan(&nobody()).expect("the receipt must plan");
        assert_eq!(
            cleanup.files[1].content,
            Content::Link(PathBuf::from("../a/first"))
        );
        fs::remove_file(&last).unwrap();
        write(&last, b"first");
        assert_eq!(
            site.untouched("a superseded run", |site| { site.run(&cleanup, &nobody()) })
                .expect("run must decide"),
            Outcome::Superseded
        );
    }
}

#[test]
fn run_supersedes_when_a_file_became_a_directory_or_a_socket() {
    {
        let pair = planned_pair();
        fs::remove_file(&pair.last).unwrap();
        write(&pair.last.join("inside"), b"inside");
        pair.assert_superseded();
    }
    {
        let pair = planned_pair();
        fs::remove_file(&pair.last).unwrap();
        let _listener = UnixListener::bind(&pair.last).unwrap();
        pair.assert_superseded();
    }
}

#[test]
fn run_supersedes_when_a_link_now_points_elsewhere() {
    let site = Site::create();
    let first = site.share.join("a/first");
    let icon = site.share.join("b/icon");
    let last = site.share.join("b/last");
    write(&first, b"first");
    write(&last, b"last");
    symlink("../a/first", &icon).unwrap();
    site.write_receipt(&[first.clone(), last.clone(), icon.clone()]);
    let cleanup = site.plan(&nobody()).expect("the receipt must plan");
    assert_eq!(cleanup.files.len(), 3);
    fs::remove_file(&icon).unwrap();
    symlink("../a/second", &icon).unwrap();
    assert_eq!(
        site.untouched("a superseded run", |site| { site.run(&cleanup, &nobody()) })
            .expect("run must decide"),
        Outcome::Superseded
    );
}

#[test]
fn run_supersedes_when_a_directory_on_the_way_became_a_link() {
    let pair = planned_pair();
    let folder = pair.last.parent().unwrap().to_path_buf();
    fs::rename(&folder, folder.with_file_name("moved")).unwrap();
    symlink("moved", &folder).unwrap();
    pair.assert_superseded();
}

#[test]
fn run_supersedes_when_a_file_gained_a_package_owner() {
    let pair = planned_pair();
    let gained = pair.last.clone();
    let dpkg = move |path: &Path| -> Result<bool, String> { Ok(path == gained.as_path()) };
    assert_eq!(
        pair.site
            .untouched("a superseded run", |site| {
                site.run(&pair.cleanup, &dpkg)
            })
            .expect("run must decide"),
        Outcome::Superseded
    );
    assert_eq!(
        pair.site
            .run(&pair.cleanup, &nobody())
            .expect("ownership is asked anew on every attempt"),
        Outcome::Completed
    );
    assert_absent(&[&pair.first, &pair.last, &pair.site.receipt]);
    assert_eq!(pair.neighbour("a"), b"unlisted");
    assert_eq!(pair.neighbour("b"), b"unlisted");
}

#[test]
fn run_fails_and_removes_nothing_when_a_file_owner_cannot_be_read() {
    // Three files, so the owner query may fail on the first, a middle or the
    // last one. Whichever it is, nothing may have been removed before it.
    let site = Site::create();
    let files = [
        site.share.join("a/first"),
        site.share.join("m/middle"),
        site.share.join("z/last"),
    ];
    for path in &files {
        write(path, b"listed");
        write(&path.with_file_name("neighbour"), b"unlisted");
    }
    site.write_receipt(&files.to_vec());
    let cleanup = site.plan(&nobody()).expect("the receipt must plan");
    assert_eq!(cleanup.files.len(), 3);
    for failing in &files {
        let failing = failing.clone();
        let shown = failing.display().to_string();
        let dpkg = move |path: &Path| -> Result<bool, String> {
            if path == failing.as_path() {
                Err("dpkg-query failed".into())
            } else {
                Ok(false)
            }
        };
        assert!(
            site.untouched("a run whose owner query fails", |site| {
                site.run(&cleanup, &dpkg)
            })
            .is_err(),
            "one unreadable owner fails the whole run: {shown}"
        );
    }
    assert_eq!(
        site.run(&cleanup, &nobody()).expect("run must succeed"),
        Outcome::Completed
    );
    assert_absent(&[&site.receipt, &files[0], &files[1], &files[2]]);
    for path in &files {
        assert_eq!(
            fs::read(path.with_file_name("neighbour")).unwrap(),
            b"unlisted"
        );
    }
}

#[test]
fn run_fails_and_removes_nothing_for_manifest_paths_that_break_the_rules() {
    let pair = planned_pair();
    let outside = pair.site.base.join("elsewhere/file");
    write(&outside, b"outside");
    // Each list holds one file only, so no other path rule can refuse the list
    // before the rule under test sees its path. The roots are chosen so that
    // the root rule alone would accept every path but the last one.
    let share = pair.site.share.as_path();
    let wide = [pair.site.base.as_path()];
    let variants: [(Cleanup, &[&Path], &str); 4] = [
        (
            pair.listing_only(1, PathBuf::from("share/b/last")),
            &[Path::new("share")],
            "a relative path beneath a relative root",
        ),
        (
            // `share/b` exists, so every component can be walked and the file
            // is the one planned: only its `..` can make this list refused.
            pair.listing_only(1, pair.site.share.join("b/../b/last")),
            &[share],
            "a path with a parent component beneath the root",
        ),
        (
            pair.listing_only(1, pair.site.receipt.clone()),
            &wide,
            "the receipt listed as a file beneath the root",
        ),
        (
            pair.listing_only(1, outside.clone()),
            &[share],
            "a path beneath no root given",
        ),
    ];
    for (variant, roots, rule) in &variants {
        pair.site.untouched("a refused run", |site| {
            assert!(
                run(variant, &site.receipt, roots, &nobody()).is_err(),
                "{rule} must be refused"
            );
        });
    }

    // Without the receipt, a conforming list whose files are all gone counts as
    // completed. A list that breaks a path rule is still an error: the rule
    // holds for the list itself, and is not only applied while walking files.
    let relative = pair.listing_only(1, PathBuf::from("share/b/last"));
    let roots = [Path::new("share")];
    fs::remove_file(&pair.site.receipt).unwrap();
    fs::remove_file(&pair.last).unwrap();
    assert_eq!(
        pair.site
            .untouched("a completed run without effects", |site| {
                run(
                    &pair.listing_only(1, pair.last.clone()),
                    &site.receipt,
                    site.roots().as_slice(),
                    &nobody(),
                )
            })
            .expect("a conforming list whose file is gone completes"),
        Outcome::Completed
    );
    assert!(
        pair.site
            .untouched("a refused run", |site| {
                run(&relative, &site.receipt, &roots, &nobody())
            })
            .is_err(),
        "a relative path must be refused even without the receipt"
    );
    write(&pair.last, b"last");
    write(
        &pair.site.receipt,
        &receipt_bytes(&[pair.last.clone(), pair.first.clone()]),
    );

    // The list must stay sorted by path and without duplicates.
    let mut unsorted = pair.cleanup.clone();
    unsorted.files.swap(0, 1);
    let mut duplicated = pair.cleanup.clone();
    duplicated.files[1] = duplicated.files[0].clone();
    let mut repeated = pair.cleanup.clone();
    repeated.files.push(repeated.files[1].clone());
    for variant in [&unsorted, &duplicated, &repeated] {
        pair.assert_refused(variant, &pair.site.roots());
    }
}

#[test]
fn run_fails_when_the_receipt_argument_differs_from_the_planned_one() {
    let pair = planned_pair();
    let elsewhere = pair.site.receipt.with_file_name("copy.json");
    fs::copy(&pair.site.receipt, &elsewhere).unwrap();
    pair.site.untouched("a refused run", |site| {
        assert!(
            run(&pair.cleanup, &elsewhere, &site.roots(), &nobody()).is_err(),
            "another path to the same bytes is not the planned receipt"
        );
    });
    assert_eq!(
        pair.site
            .run(&pair.cleanup, &nobody())
            .expect("the planned receipt runs"),
        Outcome::Completed
    );
    assert_absent(&[&pair.first, &pair.last, &pair.site.receipt]);
    assert!(present(&elsewhere), "the copy was never part of the list");
}

#[test]
fn run_fails_and_keeps_the_receipt_while_a_file_cannot_be_removed() {
    let pair = planned_pair();
    let folder = pair.last.parent().unwrap().to_path_buf();
    let _restore = Restore(folder.clone());
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    assert!(
        fs::remove_file(&pair.last).is_err(),
        "the read-only folder must block removal"
    );
    assert!(
        pair.site.run(&pair.cleanup, &nobody()).is_err(),
        "a removal that fails is reported"
    );
    assert!(present(&pair.site.receipt), "the receipt must still exist");
    assert_eq!(fs::read(&pair.last).unwrap(), b"last");
    assert_eq!(pair.neighbour("b"), b"unlisted");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        pair.site
            .run(&pair.cleanup, &nobody())
            .expect("the removal completes once the folder is writable again"),
        Outcome::Completed
    );
    assert_absent(&[&pair.first, &pair.last, &pair.site.receipt]);
    assert_eq!(pair.neighbour("a"), b"unlisted");
    assert_eq!(pair.neighbour("b"), b"unlisted");
}

// ---------------------------------------------------------------------------
// G.5j: rules the first 29 tests do not reach.
// ---------------------------------------------------------------------------

/// A string that appears only in paths read from a receipt or from a list.
/// Neither the receipt path nor any root contains it, so an error carrying it
/// repeats a path it was given.
const MARKER: &str = "g5j-sentinel-4f1c9e7b";

/// A second marker, carried only by the text of an `owned` error, so that a
/// repeated path and a repeated answer can be told apart.
const ANSWER: &str = "g5j-answer-8d2b6f0a";

/// Linux `O_NONBLOCK`, to open a FIFO without waiting for its other end.
const NONBLOCK: i32 = 0o4000;

unsafe extern "C" {
    fn mkfifo(path: *const std::ffi::c_char, mode: u32) -> i32;
}

/// Creates a named pipe at `path` with `mkfifo(2)`. No other program runs.
fn make_fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a valid NUL-terminated path that outlives the call,
    // and `mkfifo` only creates the pipe.
    let result = unsafe { mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(result, 0, "mkfifo: {}", std::io::Error::last_os_error());
}

/// Ten seconds: the longest any test waits for a `run` that should return, and
/// again the longest it keeps releasing one that does not.
const TEN_SECONDS: Duration = Duration::from_secs(10);

/// How often a `run` that is still waiting is released.
const RELEASE_EVERY: Duration = Duration::from_millis(20);

/// Opens the read-write end of the FIFO at `path` without blocking and closes
/// it at once: a waiting `open` returns, and a `read` behind it meets EOF.
fn release(path: &Path) -> std::io::Result<()> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(NONBLOCK)
        .open(path)
        .map(drop)
}

/// Calls `call` on another thread and waits ten seconds for its answer. A
/// `run` waiting on the FIFO at `blocked` has none: for ten seconds more it is
/// released every twenty milliseconds, however many times it goes back to the
/// FIFO. The thread is joined once it has answered or ended by itself. One
/// still waiting after all that cannot be ended from here: its handle is let
/// go of, the test fails with the reason, and the thread ends with the test
/// process.
fn within_ten_seconds<T: Debug + Send + 'static>(
    blocked: &Path,
    call: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (sender, receiver) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = sender.send(call());
    });
    match receiver.recv_timeout(TEN_SECONDS) {
        Ok(answer) => {
            worker
                .join()
                .expect("the thread must end once it has answered");
            return Some(answer);
        }
        Err(RecvTimeoutError::Disconnected) => {
            let ended = worker.join();
            panic!("run ended without an answer within ten seconds: {ended:?}");
        }
        Err(RecvTimeoutError::Timeout) => {}
    };
    eprintln!(
        "no answer within ten seconds; releasing {} every twenty milliseconds",
        blocked.display()
    );
    let deadline = Instant::now() + TEN_SECONDS;
    let late = loop {
        let released = release(blocked);
        match receiver.recv_timeout(RELEASE_EVERY) {
            Ok(late) => break Some(late),
            Err(RecvTimeoutError::Disconnected) => break None,
            Err(RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
            Err(RecvTimeoutError::Timeout) => {
                // Still waiting: it cannot be ended from here, so the handle
                // is let go of and the failure says why.
                drop(worker);
                panic!(
                    "run is still waiting ten seconds after it was first released ({released:?})"
                );
            }
        }
    };
    let late = match late {
        Some(late) => late,
        None => {
            let ended = worker.join();
            panic!("run ended without an answer after it was released: {ended:?}");
        }
    };
    worker
        .join()
        .expect("the thread must end once it has answered");
    eprintln!("the answer came only after the release: {late:?}");
    None
}

/// Two listed files with the same bytes, each in a directory of its own.
fn twin_files(site: &Site) -> (PathBuf, PathBuf) {
    let first = site.share.join("a/first");
    let last = site.share.join("b/last");
    write(&first, b"same");
    write(&last, b"same");
    site.write_receipt(&[first.clone(), last.clone()]);
    (first, last)
}

/// `one` and `two` must name the same inode, with every recorded field equal
/// except the path.
fn assert_one_inode(one: &Path, two: &Path) {
    let (one, two) = (recorded(one), recorded(two));
    assert_eq!(
        (one.dev, one.ino),
        (two.dev, two.ino),
        "fixture: one inode under two names"
    );
    assert_eq!(one.content, two.content, "fixture: the same bytes");
    assert_eq!(one.changed, two.changed, "fixture: the same ctime");
    assert_ne!(one.path, two.path, "fixture: two names");
}

#[test]
fn plan_refuses_two_listed_files_that_are_hard_links_of_each_other() {
    let site = Site::create();
    let (first, last) = twin_files(&site);
    let separate = site
        .untouched("a plan of two files", |site| site.plan(&nobody()))
        .expect("two separate files must plan");
    assert_eq!(separate.files.len(), 2);
    assert_ne!(separate.files[0].ino, separate.files[1].ino);
    // Removing one name would change the ctime of the other, so an interrupted
    // list could never be checked again: the plan refuses the pair outright.
    fs::remove_file(&last).unwrap();
    fs::hard_link(&first, &last).unwrap();
    assert_one_inode(&first, &last);
    site.untouched("a refused plan of hard links", |site| {
        site.plan(&nobody())
            .expect_err("two names of one inode must be refused");
    });

    // A listed file sharing its inode with a file outside the list is another
    // matter: the partner is never checked, so the pair plans and runs like
    // any other file, and the partner stays.
    fs::remove_file(&last).unwrap();
    write(&last, b"same");
    let unlisted = site.share.join("a/unlisted");
    write(&unlisted, b"same");
    fs::remove_file(&unlisted).unwrap();
    fs::hard_link(&first, &unlisted).unwrap();
    assert_one_inode(&first, &unlisted);
    let linked = site
        .untouched("a plan of a file linked to an unlisted one", |site| {
            site.plan(&nobody())
        })
        .expect("a hard link outside the list must not refuse the plan");
    assert_eq!(linked.files.len(), 2);
    assert_eq!(
        site.run(&linked, &nobody()).expect("the plan must run"),
        Outcome::Completed
    );
    assert_absent(&[&first, &last, &site.receipt]);
    assert_eq!(
        fs::read(&unlisted).unwrap(),
        b"same",
        "the partner must remain"
    );
}

#[test]
fn run_refuses_a_list_whose_two_entries_name_one_inode() {
    let site = Site::create();
    let (first, last) = twin_files(&site);
    let planned = site.plan(&nobody()).expect("two separate files must plan");
    // The list a plan would write without the rule, over files that are now
    // hard links of each other: every field is as on disk, only the inode is
    // shared.
    fs::remove_file(&last).unwrap();
    fs::hard_link(&first, &last).unwrap();
    assert_one_inode(&first, &last);
    let mut shared = planned;
    shared.files = vec![recorded(&first), recorded(&last)];
    assert_eq!(
        shared.receipt,
        recorded(&site.receipt),
        "fixture: the receipt is as recorded"
    );
    site.untouched("a refused run of one inode under two names", |site| {
        assert!(
            site.run(&shared, &nobody()).is_err(),
            "one inode under two listed names must be refused before any removal"
        );
    });

    // The same list over a second inode under `last` runs to the end.
    fs::remove_file(&last).unwrap();
    write(&last, b"same");
    let separate = site.plan(&nobody()).expect("two separate files must plan");
    assert_ne!(separate.files[0].ino, separate.files[1].ino);
    assert_eq!(
        site.run(&separate, &nobody()).expect("the plan must run"),
        Outcome::Completed
    );
    assert_absent(&[&first, &last, &site.receipt]);
}

#[test]
fn run_fails_and_keeps_the_receipt_while_a_file_directory_cannot_be_synced() {
    let pair = planned_pair();
    let folder = pair.last.parent().unwrap().to_path_buf();
    let _restore = Restore(folder.clone());
    let neighbours = [
        recorded(&pair.site.share.join("a/neighbour")),
        recorded(&pair.site.share.join("b/neighbour")),
    ];
    // Checked after every failing run, also from inside the unreadable
    // directory, where no tree snapshot can be taken: every listed file is
    // exactly as recorded or gone, and the neighbours and the receipt are
    // exactly as recorded.
    fn assert_intact(pair: &Pair, neighbours: &[Entry; 2]) {
        for entry in &pair.cleanup.files {
            let path = &entry.path;
            assert!(
                !present(path) || recorded(path) == *entry,
                "{} must be as recorded or gone",
                path.display()
            );
        }
        for neighbour in neighbours {
            assert_eq!(
                recorded(&neighbour.path),
                *neighbour,
                "an unlisted file must not change"
            );
        }
        assert_eq!(
            recorded(&pair.site.receipt),
            pair.cleanup.receipt,
            "the receipt must be as recorded"
        );
    }
    // Writable and searchable but unreadable: files can still be reached and
    // removed by name, while the directory itself cannot be opened to sync it.
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o300)).unwrap();
    assert!(
        fs::File::open(&folder).is_err(),
        "fixture: the directory cannot be opened"
    );
    assert_eq!(
        fs::read(&pair.last).unwrap(),
        b"last",
        "fixture: its files are still reachable by name"
    );
    let probe = folder.join("probe");
    write(&probe, b"probe");
    fs::remove_file(&probe).expect("fixture: a file in it can be removed");
    assert!(
        pair.site.run(&pair.cleanup, &nobody()).is_err(),
        "a directory that cannot be synced must fail the run"
    );
    // A run may remove the files and then fail to sync them, or remove
    // nothing it cannot sync first: either way, nothing else may differ.
    assert_intact(&pair, &neighbours);

    // As after an attempt that was interrupted once the files were gone: the
    // directory still cannot be synced, and that alone must refuse to
    // conclude the run.
    for path in [&pair.first, &pair.last] {
        if present(path) {
            fs::remove_file(path).unwrap();
        }
    }
    assert!(
        pair.site.run(&pair.cleanup, &nobody()).is_err(),
        "a directory that still cannot be synced must fail the run again"
    );
    assert_intact(&pair, &neighbours);
    assert_absent(&[&pair.first, &pair.last]);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        pair.site
            .run(&pair.cleanup, &nobody())
            .expect("the directory can be synced again"),
        Outcome::Completed
    );
    assert_absent(&[&pair.first, &pair.last, &pair.site.receipt]);
    for neighbour in &neighbours {
        assert_eq!(recorded(&neighbour.path), *neighbour);
    }
}

#[test]
fn run_fails_while_the_receipt_directory_cannot_be_synced_and_completes_once_it_can() {
    let pair = planned_pair();
    let folder = pair.site.receipt.parent().unwrap().to_path_buf();
    // The receipt has a directory of its own, apart from both file directories.
    assert_ne!(folder, pair.first.parent().unwrap().to_path_buf());
    assert_ne!(folder, pair.last.parent().unwrap().to_path_buf());
    let _restore = Restore(folder.clone());
    let receipt = fs::read(&pair.site.receipt).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o300)).unwrap();
    assert!(
        fs::File::open(&folder).is_err(),
        "fixture: the directory cannot be opened"
    );
    assert_eq!(
        fs::read(&pair.site.receipt).unwrap(),
        receipt,
        "fixture: the receipt is still reachable by name"
    );
    assert!(
        pair.site.run(&pair.cleanup, &nobody()).is_err(),
        "a receipt directory that cannot be synced must fail the run"
    );
    // The receipt is either still whole or already removed, never damaged.
    assert!(
        fs::read(&pair.site.receipt).map_or(true, |bytes| bytes == receipt),
        "a failed run must not damage the receipt"
    );
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        pair.site
            .run(&pair.cleanup, &nobody())
            .expect("the receipt directory can be synced again"),
        Outcome::Completed
    );
    assert_absent(&[&pair.first, &pair.last, &pair.site.receipt]);
    assert_eq!(pair.neighbour("a"), b"unlisted");
    assert_eq!(pair.neighbour("b"), b"unlisted");
}

#[test]
fn run_completes_when_a_file_directory_was_replaced_by_a_fifo() {
    // Each listed file in turn loses its directory after the plan: the
    // directory is moved away with its files and a FIFO takes its name.
    for replaced in ["a", "b"] {
        let pair = planned_pair();
        let folder = pair.site.share.join(replaced);
        let moved = pair.site.share.join("moved");
        fs::rename(&folder, &moved).unwrap();
        make_fifo(&folder);
        assert!(
            fs::symlink_metadata(&folder).unwrap().file_type().is_fifo(),
            "fixture: {} must be the FIFO",
            folder.display()
        );
        let (under_fifo, other) = if replaced == "a" {
            (&pair.first, &pair.last)
        } else {
            (&pair.last, &pair.first)
        };
        let moved_file = moved.join(under_fifo.file_name().unwrap());
        let moved_bytes = fs::read(&moved_file).unwrap();
        let cleanup = pair.cleanup.clone();
        let receipt = pair.site.receipt.clone();
        let root = pair.site.share.clone();
        let answer = within_ten_seconds(&folder, move || {
            let roots = [root.as_path()];
            run(&cleanup, &receipt, &roots, &nobody())
        })
        .expect("run must not wait on a FIFO standing in for a directory");
        assert_eq!(
            answer.expect("run must decide"),
            Outcome::Completed,
            "a file whose parent is no longer a directory counts as absent"
        );
        assert_absent(&[other, &pair.site.receipt]);
        assert!(
            fs::symlink_metadata(&folder).unwrap().file_type().is_fifo(),
            "the FIFO must remain"
        );
        // The moved directory and everything in it was never part of the list.
        assert_eq!(fs::read(&moved_file).unwrap(), moved_bytes);
        assert_eq!(fs::read(moved.join("neighbour")).unwrap(), b"unlisted");
        assert_eq!(
            pair.neighbour(if replaced == "a" { "b" } else { "a" }),
            b"unlisted"
        );
    }
}

#[test]
fn plan_accepts_a_receipt_of_exactly_eight_mib_and_refuses_a_larger_one() {
    let site = Site::create();
    let good = site.share.join("good");
    write(&good, b"good");
    let limit = 8 * 1024 * 1024;
    let mut padded = receipt_bytes(&[good.clone()]);
    assert!(padded.len() < limit, "fixture: room to pad");
    // Trailing whitespace leaves the same JSON document, only longer.
    padded.resize(limit, b' ');
    assert!(
        serde_json::from_slice::<Value>(&padded).is_ok(),
        "fixture: still JSON"
    );
    write(&site.receipt, &padded);
    let cleanup = site
        .untouched("a plan of an 8 MiB receipt", |site| site.plan(&nobody()))
        .expect("a receipt of exactly 8 MiB must plan");
    assert_eq!(cleanup.files, vec![recorded(&good)]);
    assert_eq!(cleanup.receipt, recorded(&site.receipt));
    padded.push(b' ');
    write(&site.receipt, &padded);
    assert_eq!(
        fs::metadata(&site.receipt).unwrap().len(),
        limit as u64 + 1,
        "fixture: one byte over"
    );
    site.untouched("a plan of a larger receipt", |site| {
        assert!(
            site.plan(&nobody()).is_err(),
            "one byte over 8 MiB must be refused"
        );
    });
}

#[test]
fn plan_errors_do_not_repeat_paths_read_from_the_receipt() {
    let site = Site::create();
    let good = site.share.join("good");
    let marker = PathBuf::from(MARKER);
    let parent = site.share.join(&marker);
    let linked = site.share.join("alias").join(&marker);
    let outside = site.base.join("elsewhere").join(&marker);
    write(&good, b"good");
    fs::create_dir(&parent).unwrap();
    write(&site.share.join("real").join(&marker), b"behind a link");
    symlink("real", site.share.join("alias")).unwrap();
    write(&outside, b"outside");
    assert!(
        !site.receipt.display().to_string().contains(MARKER)
            && site
                .roots()
                .iter()
                .all(|root| !root.display().to_string().contains(MARKER)),
        "fixture: neither the receipt path nor a root carries the marker"
    );
    site.write_receipt(&[good.clone()]);
    site.untouched("a plan without the marker", |site| {
        site.plan(&nobody())
            .expect("the receipt without the marker must plan");
    });
    // The marker is a directory on the way, a file behind a link, a file
    // beneath no root, and a directory in place of a file.
    let variants = [
        (parent.join("../good"), "a parent component"),
        (linked.clone(), "a linked directory on the way"),
        (outside.clone(), "a path beneath no root"),
        (parent.clone(), "a directory"),
    ];
    for (bad, what) in variants {
        assert!(
            bad.display().to_string().contains(MARKER),
            "fixture: {what} carries the marker"
        );
        site.write_receipt(&[good.clone(), bad]);
        site.untouched("a refused plan", |site| {
            let error = site.plan(&nobody()).expect_err("it must be refused");
            assert!(
                !error.contains(MARKER),
                "{what}: the error repeats the marker: {error}"
            );
        });
    }
    // The text of an `owned` error is not the implementation's to repeat, and
    // neither is the path it was asked about: the listed file carries the
    // marker, and the answer carries one of its own.
    let asked = RefCell::new(Vec::new());
    let unreadable = |path: &Path| -> Result<bool, String> {
        asked.borrow_mut().push(path.to_path_buf());
        Err(format!("dpkg-query failed for {ANSWER}"))
    };
    let owned_file = parent.join("good");
    write(&owned_file, b"good");
    site.write_receipt(&[owned_file]);
    site.untouched("a plan whose owner query fails", |site| {
        let error = site
            .plan(&unreadable)
            .expect_err("an unreadable owner must fail the plan");
        assert!(
            !error.contains(MARKER) && !error.contains(ANSWER),
            "the error repeats the path or the answer: {error}"
        );
    });
    let asked = asked.into_inner();
    assert!(
        !asked.is_empty()
            && asked
                .iter()
                .all(|path| path.display().to_string().contains(MARKER)),
        "fixture: the owner query must have asked about the marked path: {asked:?}"
    );
}

#[test]
fn run_errors_do_not_repeat_paths_read_from_the_list() {
    let pair = planned_pair();
    let site = &pair.site;
    let marker = PathBuf::from(MARKER);
    let parent = site.share.join(&marker);
    fs::create_dir(&parent).unwrap();
    let with_parent = parent.join("../b/last");
    let outside = site.base.join("elsewhere").join(&marker);
    write(&outside, b"outside");
    let linked = site.share.join("alias").join(&marker);
    write(&site.share.join("real").join(&marker), b"behind a link");
    symlink("real", site.share.join("alias")).unwrap();
    assert!(
        !site.receipt.display().to_string().contains(MARKER),
        "fixture: the receipt path does not carry the marker"
    );
    // Each list holds one entry recorded from disk, so only its path can
    // stand out: the rules for the list itself refuse it.
    for (entry, what) in [
        (recorded(&with_parent), "a parent component"),
        (recorded(&outside), "a path beneath no root"),
    ] {
        assert!(
            entry.path.display().to_string().contains(MARKER),
            "fixture: {what} carries the marker"
        );
        let mut single = pair.cleanup.clone();
        single.files = vec![entry];
        site.untouched("a refused run", |site| {
            let error = site
                .run(&single, &nobody())
                .expect_err("it must be refused");
            assert!(
                !error.contains(MARKER),
                "{what}: the error repeats the marker: {error}"
            );
        });
    }

    // A linked directory on the way and a directory in place of a file are
    // read from disk, not from the list. Run reports them as superseded, as
    // the tests above require, or refuses them; neither answer may repeat the
    // path.
    let meta = fs::symlink_metadata(&parent).unwrap();
    let directory = Entry {
        path: parent.clone(),
        content: Content::File(digest(b"")),
        dev: meta.dev(),
        ino: meta.ino(),
        changed: (meta.ctime(), meta.ctime_nsec()),
    };
    for (entry, what) in [
        (recorded(&linked), "a linked directory on the way"),
        (directory, "a directory"),
    ] {
        assert!(
            entry.path.display().to_string().contains(MARKER),
            "fixture: {what} carries the marker"
        );
        let mut single = pair.cleanup.clone();
        single.files = vec![entry];
        site.untouched("a run over a difference on disk", |site| {
            match site.run(&single, &nobody()) {
                Ok(Outcome::Superseded) => {}
                Err(error) => {
                    assert!(
                        !error.contains(MARKER),
                        "{what}: the error repeats the marker: {error}"
                    );
                }
                answer => panic!("{what}: unexpected answer {answer:?}"),
            }
        });
    }

    // The text of an `owned` error is not the implementation's to repeat, and
    // neither is the path it was asked about: a real list whose paths carry
    // the marker, planned first, and an answer carrying one of its own.
    let site = Site::create();
    let marked = site.share.join(MARKER);
    let files = [marked.join("first"), marked.join("last")];
    for path in &files {
        write(path, b"listed");
    }
    site.write_receipt(&files.to_vec());
    let cleanup = site.plan(&nobody()).expect("the receipt must plan");
    assert_eq!(cleanup.files.len(), 2);
    assert!(
        cleanup
            .files
            .iter()
            .all(|entry| entry.path.display().to_string().contains(MARKER)),
        "fixture: the list carries the marker"
    );
    let asked = RefCell::new(Vec::new());
    let unreadable = |path: &Path| -> Result<bool, String> {
        asked.borrow_mut().push(path.to_path_buf());
        Err(format!("dpkg-query failed for {ANSWER}"))
    };
    site.untouched("a run whose owner query fails", |site| {
        let error = site
            .run(&cleanup, &unreadable)
            .expect_err("an unreadable owner must fail the run");
        assert!(
            !error.contains(MARKER) && !error.contains(ANSWER),
            "the error repeats the path or the answer: {error}"
        );
    });
    let asked = asked.into_inner();
    assert!(
        !asked.is_empty()
            && asked
                .iter()
                .all(|path| path.display().to_string().contains(MARKER)),
        "fixture: the owner query must have asked about the marked paths: {asked:?}"
    );
    assert_eq!(
        site.run(&cleanup, &nobody())
            .expect("the list itself must run"),
        Outcome::Completed
    );
    assert_absent(&[&files[0], &files[1], &site.receipt]);
}

#[test]
fn run_errors_do_not_repeat_a_path_whose_file_cannot_be_removed() {
    let site = Site::create();
    let folder = site.share.join("locked");
    let listed = folder.join(MARKER);
    write(&listed, b"listed");
    write(&folder.join("neighbour"), b"unlisted");
    site.write_receipt(&[listed.clone()]);
    let cleanup = site.plan(&nobody()).expect("the receipt must plan");
    assert_eq!(cleanup.files, vec![recorded(&listed)]);
    let _restore = Restore(folder.clone());
    let receipt = fs::read(&site.receipt).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    assert!(
        fs::remove_file(&listed).is_err(),
        "fixture: the read-only folder blocks removal"
    );
    site.untouched("a run that cannot remove its file", |site| {
        let error = site
            .run(&cleanup, &nobody())
            .expect_err("a removal that fails is reported");
        assert!(
            !error.contains(MARKER),
            "the error repeats the marker: {error}"
        );
    });
    assert_eq!(fs::read(&site.receipt).unwrap(), receipt);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        site.run(&cleanup, &nobody())
            .expect("the removal completes once the folder is writable again"),
        Outcome::Completed
    );
    assert_absent(&[&listed, &site.receipt]);
    assert_eq!(fs::read(folder.join("neighbour")).unwrap(), b"unlisted");
}
