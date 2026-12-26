//! Reads the component manifest an installed Yu OS system package ships.

use std::ffi::{CStr, CString};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use serde::Deserialize;

const DIRECTORY: &str = "/usr/lib/yuos/system-components.d";
const MAX_BYTES: u64 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Component {
    Core,
    Base,
    Desktop,
}

/// The names stay strings: a derived enum would also accept `{"core":null}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u8,
    component: String,
    package: String,
}

/// `owners` is every package that dpkg says owns the manifest file. `Ok(None)` means
/// only that the file is not there, not that the package was never installed.
pub(crate) fn read_manifest(package: &str, owners: &[String]) -> Result<Option<Component>, String> {
    read_from(Path::new(DIRECTORY), 0, package, owners)
}

fn read_from(
    dir: &Path,
    uid: u32,
    package: &str,
    owners: &[String],
) -> Result<Option<Component>, String> {
    // Must match packaging/deb/stage-component.sh.
    let (label, component) = match package {
        "yuos-core" => ("core", Component::Core),
        "yuos-base" => ("base", Component::Base),
        "yuos-desktop" | "yuos-desktop-ubuntu" => ("desktop", Component::Desktop),
        _ => return Err(format!("{package:?} is not a Yu OS system package")),
    };
    let fail = |reason: &str| format!("Component manifest for {package}: {reason}");
    let io_error = |action: &str, error: io::Error| fail(&format!("cannot {action}: {error}"));

    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir);
    let directory = match directory {
        Ok(directory) => directory,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error("open its directory", error)),
    };
    let metadata = directory
        .metadata()
        .map_err(|error| io_error("inspect its directory", error))?;
    if !metadata.is_dir() || !trusted(&metadata, uid) {
        return Err(fail("its directory is not trusted"));
    }

    let name = CString::new(format!("{package}.json")).map_err(|_| fail("invalid file name"))?;
    let file = match open_in(&directory, &name) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error("open it", error)),
    };
    let metadata = file
        .metadata()
        .map_err(|error| io_error("inspect it", error))?;
    if !metadata.is_file() || !trusted(&metadata, uid) {
        return Err(fail("it is not a trusted regular file"));
    }
    if !matches!(owners, [owner] if owned_by(owner, package)) {
        return Err(fail("it is not owned by exactly that package"));
    }

    let mut data = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|error| io_error("read it", error))?;
    if data.len() as u64 > MAX_BYTES {
        return Err(fail("it is too large"));
    }
    // Serde would also read the fields from a JSON array.
    if data.trim_ascii_start().first() != Some(&b'{') {
        return Err(fail("it is not a JSON object"));
    }
    let manifest: Manifest =
        serde_json::from_slice(&data).map_err(|error| fail(&format!("invalid JSON: {error}")))?;
    if manifest.schema != 1 {
        return Err(fail("unsupported schema"));
    }
    if manifest.package != package || manifest.component != label {
        return Err(fail("it names a different package or component"));
    }
    Ok(Some(component))
}

fn trusted(metadata: &Metadata, uid: u32) -> bool {
    metadata.uid() == uid && metadata.mode() & 0o022 == 0
}

/// dpkg adds `:<architecture>` to some owner names.
fn owned_by(owner: &str, package: &str) -> bool {
    let Some(suffix) = owner.strip_prefix(package) else {
        return false;
    };
    suffix.is_empty()
        || suffix.strip_prefix(':').is_some_and(|architecture| {
            architecture.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                && architecture
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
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
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/manifest.rs");
}
