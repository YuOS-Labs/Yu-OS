//! Read-only FUSE snapshot support for the OS file picker (`/run/yuos/opened-files`).

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

pub(crate) mod picker;

/// Implemented by a Root-held authority-store read grant for a picker snapshot.
pub(crate) trait ReadLeaseCheck: Send + Sync {
    fn require(&self) -> Result<(), String>;
}

pub(crate) fn validate_relative(relative: &Path) -> Result<(), String> {
    let bytes = relative.as_os_str().as_encoded_bytes();
    if bytes.is_empty() {
        return Ok(());
    }
    if bytes.len() > 4096
        || bytes.split(|byte| *byte == b'/').count() > 64
        || bytes.split(|byte| *byte == b'/').any(|part| {
            part.is_empty()
                || matches!(part, b"." | b"..")
                || part
                    .iter()
                    .any(|byte| matches!(byte, 0 | b'*' | b'?' | b'[' | b']'))
        })
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(
            "selected file path must be a bounded literal owner-relative path".into(),
        );
    }
    Ok(())
}

pub(crate) fn fingerprint(metadata: &std::fs::Metadata) -> [u64; 8] {
    [
        metadata.dev(),
        metadata.ino(),
        metadata.len(),
        metadata.mtime() as u64,
        metadata.mtime_nsec() as u64,
        metadata.ctime() as u64,
        metadata.ctime_nsec() as u64,
        metadata.nlink(),
    ]
}

pub(crate) fn request_leader(pid: u32) -> Result<i32, i32> {
    let mut status = String::new();
    File::open(format!("/proc/{pid}/status"))
        .map_err(|e| e.raw_os_error().unwrap_or(libc::EIO))?
        .take(16385)
        .read_to_string(&mut status)
        .map_err(|e| e.raw_os_error().unwrap_or(libc::EIO))?;
    if status.len() > 16384 {
        return Err(libc::EACCES);
    }
    status
        .lines()
        .find_map(|line| line.strip_prefix("Tgid:"))
        .and_then(|value| value.trim().parse::<i32>().ok())
        .ok_or(libc::EACCES)
}

pub(crate) fn mount_at(path: &Path) -> Result<Option<(u64, String)>, String> {
    let path = path
        .to_str()
        .ok_or("native filesystem mountpoint is not UTF-8")?;
    if path.contains([' ', '\n', '\\']) {
        return Err("invalid private mountpoint".into());
    }
    let info =
        std::fs::read_to_string("/proc/self/mountinfo").map_err(|error| error.to_string())?;
    for line in info.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.get(4) == Some(&path) {
            let separator = fields
                .iter()
                .position(|field| *field == "-")
                .ok_or("invalid mount record")?;
            let id = fields[0].parse().map_err(|_| "invalid mount identity")?;
            return Ok(Some((
                id,
                fields
                    .get(separator + 1)
                    .ok_or("missing mount type")?
                    .to_string(),
            )));
        }
    }
    Ok(None)
}
