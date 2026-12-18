//! Self-signed server identity. TLS authenticates the server, so the status
//! command shows the fingerprint users compare in their RDP client.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

pub const DIR: &str = "/var/lib/yuos/remote-desktop";

pub fn ensure() -> Result<(PathBuf, PathBuf)> {
    let dir = Path::new(DIR);
    let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    std::fs::create_dir_all(dir)?;
    // Users read the fingerprint; the key itself is 0600.
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    if cert.is_file() && key.is_file() {
        return Ok((cert, key));
    }
    let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().to_owned();
    let names: Vec<String> = [host, "localhost".to_owned()].into_iter().filter(|name| !name.is_empty()).collect();
    let generated = rcgen::generate_simple_self_signed(names).context("generate TLS identity")?;
    write(&key, 0o600, generated.key_pair.serialize_pem().as_bytes())?;
    write(&dir.join("cert.sha256"), 0o644, colon_hex(&Sha256::digest(generated.cert.der())).as_bytes())?;
    write(&cert, 0o644, generated.cert.pem().as_bytes())?;
    Ok((cert, key))
}

pub fn fingerprint() -> Option<String> {
    std::fs::read_to_string(Path::new(DIR).join("cert.sha256")).ok()
}

fn write(path: &Path, mode: u32, data: &[u8]) -> Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(mode).open(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

fn colon_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join(":")
}
