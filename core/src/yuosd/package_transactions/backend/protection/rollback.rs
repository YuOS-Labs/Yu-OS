//! Reads which components the system updater's rollback record names.
//!
//! The first scan uses this only as a hint that a component was once installed and is
//! gone now. It never authorizes an install or a rollback.

use std::ffi::CStr;
use std::fmt;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use serde::Deserialize;
use serde::de::{Deserializer, Error, MapAccess, Visitor};
use serde_json::error::Category;

use super::manifest::Component;

/// `ROOT` in desktop/hyprland-yuos/session/yuos-updates.
const DIRECTORY: &str = "/var/lib/yuos-updates";
const FILE: &CStr = c"rollback.json";
const MAX_BYTES: u64 = 1024 * 1024;
/// `PACKAGES` in the updater. The components must match packaging/deb/stage-component.sh.
const PACKAGES: [(&str, Component); 4] = [
    ("yuos-core", Component::Core),
    ("yuos-base", Component::Base),
    ("yuos-desktop", Component::Desktop),
    ("yuos-desktop-ubuntu", Component::Desktop),
];

/// The updater also writes `saved_at` and `archives`. Neither is read here.
#[derive(Deserialize)]
struct Record {
    packages: Packages,
}

struct Packages(Vec<Component>);

/// The components the rollback record names, each at most once. Empty means only that
/// the updater has saved no record.
pub(crate) fn read_rollback() -> Result<Vec<Component>, String> {
    read_from(Path::new(DIRECTORY), 0)
}

fn read_from(dir: &Path, uid: u32) -> Result<Vec<Component>, String> {
    let fail = |reason: &str| format!("Updater rollback record: {reason}");
    let io_error = |action: &str, error: io::Error| fail(&format!("cannot {action}: {error}"));

    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir);
    let directory = match directory {
        Ok(directory) => directory,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error("open its directory", error)),
    };
    let metadata = directory
        .metadata()
        .map_err(|error| io_error("inspect its directory", error))?;
    if !metadata.is_dir() || !trusted(&metadata, uid) {
        return Err(fail("its directory is not trusted"));
    }

    let file = match open_in(&directory, FILE) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error("open it", error)),
    };
    let metadata = file
        .metadata()
        .map_err(|error| io_error("inspect it", error))?;
    if !metadata.is_file() || !trusted(&metadata, uid) || metadata.nlink() != 1 {
        return Err(fail("it is not a trusted regular file"));
    }

    let mut data = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|error| io_error("read it", error))?;
    if data.len() as u64 > MAX_BYTES {
        return Err(fail("it is too large"));
    }
    // Serde would also read the field from a JSON array.
    if data.trim_ascii_start().first() != Some(&b'{') {
        return Err(fail("it is not a JSON object"));
    }
    // Serde does not check the encoding of strings in fields it skips.
    let text = std::str::from_utf8(&data).map_err(|_| fail("it is not valid UTF-8"))?;
    // Serde's own message can quote the file, so only the position is reported.
    let record: Record = serde_json::from_str(text).map_err(|error| {
        let reason = match error.classify() {
            Category::Eof => "it is truncated",
            Category::Data => "it has no valid package list",
            Category::Syntax | Category::Io => "it is not valid JSON",
        };
        fail(&format!(
            "{reason} (line {}, column {})",
            error.line(),
            error.column()
        ))
    })?;
    Ok(record.packages.0)
}

impl<'de> Deserialize<'de> for Packages {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Names;

        impl<'de> Visitor<'de> for Names {
            type Value = Packages;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an object of package versions")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Packages, A::Error> {
                let mut named = [false; PACKAGES.len()];
                while let Some(name) = map.next_key::<String>()? {
                    let version = map.next_value::<String>()?;
                    let index = PACKAGES
                        .iter()
                        .position(|(known, _)| *known == name)
                        .ok_or_else(|| A::Error::custom("unknown package"))?;
                    if std::mem::replace(&mut named[index], true) {
                        return Err(A::Error::custom("repeated package"));
                    }
                    if !valid_version(&version) {
                        return Err(A::Error::custom("invalid version"));
                    }
                }
                let mut components = Vec::new();
                for ((_, component), named) in PACKAGES.iter().zip(named) {
                    if named && !components.contains(component) {
                        components.push(*component);
                    }
                }
                if components.is_empty() {
                    return Err(A::Error::custom("no packages"));
                }
                Ok(Packages(components))
            }
        }

        deserializer.deserialize_map(Names)
    }
}

/// `VERSION` in the updater.
fn valid_version(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b':' | b'~' | b'-'))
}

fn trusted(metadata: &Metadata, uid: u32) -> bool {
    metadata.uid() == uid && metadata.mode() & 0o022 == 0
}

/// Opens `name` in the directory that was checked, whatever its path names now.
fn open_in(directory: &File, name: &CStr) -> io::Result<File> {
    // O_NONBLOCK keeps a FIFO from blocking before its type can be checked.
    let flags =
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: the descriptor and the NUL-terminated name both outlive the call.
    let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat just returned this descriptor and nothing else owns it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/rollback.rs");
}
