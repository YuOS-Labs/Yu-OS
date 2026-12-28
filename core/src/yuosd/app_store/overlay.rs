//! The files one package request may remove after APT removed a package that a snapshot
//! was laid over. Rules: "Snapshot publication and removal" in
//! `package_transactions/MODULE.md`.
//!
//! A reinstalled App can have the same paths and bytes, so each file is recognized by
//! device, inode and ctime as well as by content.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, CString, OsString};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::snapshot::Receipt;
use crate::apps::store::MAX_METADATA;

/// One file as it was when the list was written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub(crate) path: PathBuf,
    pub(crate) content: Content,
    pub(crate) dev: u64,
    pub(crate) ino: u64,
    /// Seconds and nanoseconds of `ctime`.
    pub(crate) changed: (i64, i64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Content {
    /// Lowercase hexadecimal SHA-256 of a regular file.
    File(String),
    /// Target of a symbolic link, which is never followed.
    Link(PathBuf),
}

/// What one package request may remove for one App, and nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cleanup {
    pub(crate) request_id: String,
    pub(crate) app_id: String,
    pub(crate) package: String,
    pub(crate) receipt: Entry,
    /// Sorted by path, without the receipt and without duplicates.
    pub(crate) files: Vec<Entry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Completed,
    Superseded,
}

/// Reads the receipt and the files it lists, and changes nothing.
///
/// The caller must hold `super::PUBLICATION`. No lock is taken here. Errors name a listed
/// file by its position, because its path is content of the receipt.
pub(crate) fn plan(
    request_id: &str,
    receipt: &Path,
    roots: &[&Path],
    owned: &dyn Fn(&Path) -> Result<bool, String>,
) -> Result<Cleanup, String> {
    let in_receipt = |reason: String| format!("The receipt {} {reason}", receipt.display());
    let Place::Found(node) = locate(receipt_root(receipt)?, receipt).map_err(in_receipt)? else {
        return Err(in_receipt("does not exist".into()));
    };
    if !node.meta.is_file() || node.meta.len() > MAX_METADATA as u64 {
        return Err(in_receipt("is not a bounded regular file".into()));
    }
    let mut bytes = Vec::new();
    let recorded = node
        .read(receipt, Some(&mut bytes))
        .map_err(in_receipt)?
        .ok_or_else(|| in_receipt("is not a regular file".into()))?;
    // The parser quotes what it rejects, so its message is not passed on.
    let listed: Receipt =
        serde_json::from_slice(&bytes).map_err(|_| in_receipt("is not valid".into()))?;

    // Every path is checked before any of them is looked up.
    let mut paths = BTreeMap::new();
    for (index, path) in listed.synced_files.iter().enumerate() {
        let number = index + 1;
        let root = root_of(path, receipt, roots)
            .map_err(|reason| format!("File {number} of the receipt {reason}"))?;
        paths
            .entry(path.components().collect::<PathBuf>())
            .or_insert((number, root));
    }
    let mut files = Vec::new();
    let mut inodes = BTreeSet::from([(recorded.dev, recorded.ino)]);
    for (path, (number, root)) in paths {
        let fail = |reason: String| format!("File {number} of the receipt {reason}");
        let node = match locate(root, &path).map_err(fail)? {
            Place::Absent => continue,
            Place::ThroughLink => return Err(fail(LINKED_PARENT.into())),
            Place::Found(node) => node,
        };
        let entry = node
            .read(&path, None)
            .map_err(fail)?
            .ok_or_else(|| fail("is neither a file nor a link".into()))?;
        // JSON cannot hold such a target, so the list could not be saved.
        if matches!(&entry.content, Content::Link(target) if target.to_str().is_none()) {
            return Err(fail("has a target that is not valid UTF-8".into()));
        }
        if owned(&path).map_err(|_| fail(UNREADABLE_OWNER.into()))? {
            continue;
        }
        if !inodes.insert((entry.dev, entry.ino)) {
            return Err(fail(SHARED_INODE.into()));
        }
        files.push(entry);
    }
    Ok(Cleanup {
        request_id: request_id.into(),
        app_id: listed.app_id,
        package: listed.package,
        receipt: recorded,
        files,
    })
}

/// Verifies the whole list, then removes the files and last the receipt.
///
/// The caller must hold `super::PUBLICATION` from before this call until the outcome is
/// saved. No lock is taken here. Errors name a listed file by its position.
///
/// This is not atomic. A root process that ignores that lock can still change a file
/// between its verification and its removal. Each identity is compared once more right
/// before the removal, which shortens that gap and does not close it.
///
/// After an error some files may be gone. The receipt is then still there, unless only
/// saving its own removal failed, so the same list can be run again.
pub(crate) fn run(
    cleanup: &Cleanup,
    receipt: &Path,
    roots: &[&Path],
    owned: &dyn Fn(&Path) -> Result<bool, String>,
) -> Result<Outcome, String> {
    let in_receipt = |reason: String| format!("The receipt {} {reason}", receipt.display());
    let in_list = |number: usize, reason: &str| format!("File {number} of the list {reason}");
    let receipt_root = receipt_root(receipt)?;
    if cleanup.receipt.path != receipt || !matches!(cleanup.receipt.content, Content::File(_)) {
        return Err("The cleanup list belongs to another receipt".into());
    }
    let mut files = Vec::new();
    let mut inodes = BTreeSet::from([(cleanup.receipt.dev, cleanup.receipt.ino)]);
    for (index, entry) in cleanup.files.iter().enumerate() {
        let number = index + 1;
        let root =
            root_of(&entry.path, receipt, roots).map_err(|reason| in_list(number, reason))?;
        if !inodes.insert((entry.dev, entry.ino)) {
            return Err(in_list(number, SHARED_INODE));
        }
        files.push((number, entry, root));
    }
    if !files.windows(2).all(|pair| pair[0].1.path < pair[1].1.path) {
        return Err("The cleanup list is not sorted or has duplicates".into());
    }

    let receipt_present = match locate(receipt_root, receipt).map_err(in_receipt)? {
        Place::Absent => false,
        Place::Found(node) if node.matches(&cleanup.receipt).map_err(in_receipt)? => true,
        Place::Found(_) | Place::ThroughLink => return Ok(Outcome::Superseded),
    };
    let mut present = Vec::new();
    for &(number, entry, root) in &files {
        let fail = |reason: String| in_list(number, &reason);
        match locate(root, &entry.path).map_err(fail)? {
            Place::Absent => {}
            Place::Found(node)
                if receipt_present
                    && node.matches(entry).map_err(fail)?
                    && !owned(&entry.path).map_err(|_| in_list(number, UNREADABLE_OWNER))? =>
            {
                present.push((number, entry, root));
            }
            Place::Found(_) | Place::ThroughLink => return Ok(Outcome::Superseded),
        }
    }

    for (number, entry, root) in present {
        remove(entry, root).map_err(|reason| in_list(number, &reason))?;
    }
    // Files that were already gone count too: the attempt that removed them may have
    // failed before their directories were saved.
    let mut directories = BTreeMap::new();
    for &(number, entry, root) in &files {
        if let Some(directory) = entry.path.parent() {
            directories.entry(directory).or_insert((number, root));
        }
    }
    for (directory, (number, root)) in directories {
        sync(root, directory).map_err(|reason| in_list(number, &reason))?;
    }
    if receipt_present {
        remove(&cleanup.receipt, receipt_root).map_err(in_receipt)?;
    }
    sync(receipt_root, receipt_root).map_err(in_receipt)?;
    Ok(Outcome::Completed)
}

/// Removing one name of an inode changes the ctime of the other, so a list that was
/// interrupted in between could never be verified again.
const SHARED_INODE: &str = "is the same inode as another file of the list or the receipt";
const LINKED_PARENT: &str = "is reached through a linked directory";
/// Stands in for the error of `owned`, which may repeat the path.
const UNREADABLE_OWNER: &str = "has a package owner that cannot be read";

/// Where a path leads when no link beneath its root is followed.
enum Place {
    Absent,
    ThroughLink,
    Found(Node),
}

/// A directory entry of any type, opened only to identify it.
struct Node {
    parent: File,
    name: CString,
    file: File,
    meta: Metadata,
}

impl Node {
    /// Identity and content, both from one open file, or `None` if this is neither a
    /// regular file nor a link. `bytes` receives what was read from a regular file.
    fn read(&self, path: &Path, bytes: Option<&mut Vec<u8>>) -> Result<Option<Entry>, String> {
        let fail = |error: io::Error| format!("cannot be read: {error}");
        let reopened;
        let (file, content) = if self.meta.is_symlink() {
            let target = link_target(&self.file).map_err(fail)?;
            (&self.file, Some(Content::Link(target)))
        } else if self.meta.is_file() {
            // O_NONBLOCK: a FIFO may have taken the name since it was identified.
            let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY;
            reopened = open_at(&self.parent, &self.name, flags).map_err(fail)?;
            let same = stamp(&reopened.metadata().map_err(fail)?) == stamp(&self.meta);
            let digest = if same {
                digest(&reopened, self.meta.len(), bytes).map_err(fail)?
            } else {
                None
            };
            (&reopened, digest.map(Content::File))
        } else {
            return Ok(None);
        };
        let after = file.metadata().map_err(fail)?;
        match content {
            Some(content) if stamp(&after) == stamp(&self.meta) => Ok(Some(Entry {
                path: path.to_path_buf(),
                content,
                dev: after.dev(),
                ino: after.ino(),
                changed: (after.ctime(), after.ctime_nsec()),
            })),
            _ => Err("changed while it was read".into()),
        }
    }

    fn matches(&self, entry: &Entry) -> Result<bool, String> {
        // What already differs by identity is not read.
        Ok(self.is_recorded(entry) && self.read(&entry.path, None)?.as_ref() == Some(entry))
    }

    /// Whether device, inode and ctime are the recorded ones.
    fn is_recorded(&self, entry: &Entry) -> bool {
        (self.meta.dev(), self.meta.ino()) == (entry.dev, entry.ino)
            && (self.meta.ctime(), self.meta.ctime_nsec()) == entry.changed
    }
}

/// The root a listed path lies beneath, or why it must not be listed.
fn root_of<'a>(path: &Path, receipt: &Path, roots: &[&'a Path]) -> Result<&'a Path, &'static str> {
    if !is_direct(path) {
        return Err("is relative or has a parent component");
    }
    if path == receipt {
        return Err("is the receipt itself");
    }
    // The shortest root leaves the most directories to check for links.
    roots
        .iter()
        .copied()
        .filter(|root| root.is_absolute() && path != *root && path.starts_with(root))
        .min_by_key(|root| root.components().count())
        .ok_or("is not beneath an allowed directory")
}

fn receipt_root(receipt: &Path) -> Result<&Path, String> {
    receipt
        .parent()
        .filter(|_| is_direct(receipt))
        .ok_or_else(|| "The receipt path is not absolute".into())
}

fn is_direct(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|part| part == Component::ParentDir)
}

/// Opens a directory the caller chose, which may itself be a link, only to look beneath it.
fn open_root(root: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(root)
}

/// Walks from `root` to `path` one open directory at a time.
fn locate(root: &Path, path: &Path) -> Result<Place, String> {
    let fail = |error: io::Error| format!("cannot be opened: {error}");
    let relative = path
        .strip_prefix(root)
        .map_err(|_| "is not beneath its directory")?;
    let mut parent = match open_root(root) {
        Ok(directory) => directory,
        Err(error) if is_absent(&error) => return Ok(Place::Absent),
        Err(error) => return Err(fail(error)),
    };
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        let name = CString::new(part.as_os_str().as_bytes()).map_err(|_| "contains a NUL byte")?;
        // O_PATH opens a link itself, and does not act on a device or FIFO.
        let file = match open_at(&parent, &name, libc::O_PATH) {
            Ok(file) => file,
            Err(error) if is_absent(&error) => return Ok(Place::Absent),
            Err(error) => return Err(fail(error)),
        };
        let meta = file.metadata().map_err(fail)?;
        if parts.peek().is_none() {
            return Ok(Place::Found(Node {
                parent,
                name,
                file,
                meta,
            }));
        }
        if meta.is_symlink() {
            return Ok(Place::ThroughLink);
        }
        if !meta.is_dir() {
            return Ok(Place::Absent);
        }
        parent = file;
    }
    Err("names no file".into())
}

/// Unlinks a verified entry if its identity is still the recorded one.
fn remove(entry: &Entry, root: &Path) -> Result<(), String> {
    let node = match locate(root, &entry.path)? {
        Place::Absent => return Ok(()),
        Place::Found(node) if node.is_recorded(entry) => node,
        Place::Found(_) | Place::ThroughLink => return Err("changed before its removal".into()),
    };
    // SAFETY: the descriptor and the NUL-terminated name both outlive the call.
    if unsafe { libc::unlinkat(node.parent.as_raw_fd(), node.name.as_ptr(), 0) } != 0 {
        let error = io::Error::last_os_error();
        if !is_absent(&error) {
            return Err(format!("cannot be removed: {error}"));
        }
    }
    Ok(())
}

/// Saves removals in `directory`, which is `root` or lies beneath it. What is no longer a
/// directory has none to save. The shared `sync_dir` opens a path by name, which follows
/// links and waits on a FIFO, so the directory found by `locate` is synced instead.
fn sync(root: &Path, directory: &Path) -> Result<(), String> {
    let fail = |error: io::Error| format!("is in a directory that cannot be synced: {error}");
    let found = if directory == root {
        match open_root(root) {
            Ok(file) => file,
            Err(error) if is_absent(&error) => return Ok(()),
            Err(error) => return Err(fail(error)),
        }
    } else {
        match locate(root, directory)? {
            Place::Found(node) if node.meta.is_dir() => node.file,
            Place::Found(node) if node.meta.is_symlink() => return Err(LINKED_PARENT.into()),
            Place::ThroughLink => return Err(LINKED_PARENT.into()),
            Place::Found(_) | Place::Absent => return Ok(()),
        }
    };
    // An O_PATH descriptor cannot be synced. "." reopens the same directory.
    open_at(&found, c".", libc::O_RDONLY | libc::O_DIRECTORY)
        .and_then(|directory| directory.sync_all())
        .map_err(fail)
}

/// SHA-256 of exactly `size` bytes, or `None` if the file has more or fewer.
fn digest(file: &File, size: u64, mut bytes: Option<&mut Vec<u8>>) -> io::Result<Option<String>> {
    let mut hasher = crate::crypto::Sha256Stream::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut limited = file.take(size.saturating_add(1));
    let mut total = 0;
    loop {
        let count = limited.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        hasher.update(&buffer[..count]);
        if let Some(bytes) = bytes.as_deref_mut() {
            bytes.extend_from_slice(&buffer[..count]);
        }
    }
    Ok((total == size).then(|| hasher.finalize_hex()))
}

/// The target of a link opened with O_PATH.
fn link_target(link: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: the empty name selects the open link, and the kernel writes at most
    // `buffer.len()` bytes into a buffer that outlives the call.
    let count = unsafe {
        libc::readlinkat(
            link.as_raw_fd(),
            c"".as_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    let count = usize::try_from(count).map_err(|_| io::Error::last_os_error())?;
    if count == buffer.len() {
        return Err(io::Error::other("the link target is too long"));
    }
    buffer.truncate(count);
    Ok(OsString::from_vec(buffer).into())
}

/// Opens `name` in an open directory, never following a link.
fn open_at(directory: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: the descriptor and the NUL-terminated name both outlive the call.
    let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat just returned this descriptor and nothing else owns it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// Everything that shows a write, replacement or attribute change between two looks.
fn stamp(meta: &Metadata) -> [i128; 7] {
    [
        meta.dev().into(),
        meta.ino().into(),
        meta.len().into(),
        meta.mtime().into(),
        meta.mtime_nsec().into(),
        meta.ctime().into(),
        meta.ctime_nsec().into(),
    ]
}

/// A path whose parent is not a directory does not exist either.
fn is_absent(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/app_store/overlay.rs"
    ));
}
