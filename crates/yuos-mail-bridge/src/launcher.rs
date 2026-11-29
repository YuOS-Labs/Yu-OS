//! Verification that a native Mail peer is the root-owned `yuos-mail-ai-host`
//! spawned directly by a root-owned system Thunderbird binary.

use std::path::{Path, PathBuf};

use crate::{NATIVE_HOST_EXECUTABLE, THUNDERBIRD_EXECUTABLE};

pub fn validate_native_mail_launcher(pid: u32) -> Result<(), String> {
    let launcher = process_executable(pid)
        .ok_or_else(|| "native App launcher executable is unavailable".to_string())?;
    if launcher != Path::new(NATIVE_HOST_EXECUTABLE) || !root_owned_file(&launcher) {
        return Err(format!(
            "native App launcher must be the root-owned mail-ai host, got `{}`",
            launcher.display()
        ));
    }
    let parent = process_parent_pid(pid)
        .and_then(process_executable)
        .ok_or_else(|| "native App launcher parent is unavailable".to_string())?;
    let trusted_parent = (parent == Path::new(THUNDERBIRD_EXECUTABLE)
        || parent.starts_with("/usr/lib/thunderbird")
        || parent.starts_with("/usr/lib/thunderbird-esr"))
        && root_owned_file(&parent);
    if !trusted_parent {
        return Err(format!(
            "native App launcher parent must be root-owned Thunderbird, got `{}`",
            parent.display()
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn process_executable(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(not(target_os = "linux"))]
fn process_executable(_pid: u32) -> Option<PathBuf> {
    None
}

#[cfg(target_os = "linux")]
fn root_owned_file(path: &Path) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    std::fs::metadata(path)
        .map(|metadata| {
            metadata.is_file() && metadata.uid() == 0 && metadata.permissions().mode() & 0o022 == 0
        })
        .unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn root_owned_file(_path: &Path) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn process_parent_pid(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|line| {
        line.strip_prefix("PPid:")
            .and_then(|value| value.trim().parse::<u32>().ok())
    })
}

#[cfg(not(target_os = "linux"))]
fn process_parent_pid(_pid: u32) -> Option<u32> {
    None
}
