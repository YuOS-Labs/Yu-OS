use super::*;

/// `key_source` of records encrypted under the per-user master key file.
pub(super) const KEY_SOURCE: &str = "file";
/// Hex-encoded 32-byte master key stored beside the namespace directories.
pub(super) const KEY_FILE: &str = "master.key";

/// Load the owner's credential master key.
pub(super) fn load() -> CredentialResult<[u8; 32]> {
    let path = store::credentials_dir().join(KEY_FILE);
    read(&path)?.ok_or_else(|| {
        CredentialError::unavailable(
            "master_key.read",
            format!(
                "credential master key {} is missing; store the credential again",
                path.display()
            ),
        )
    })
}

/// Load the owner's credential master key, creating it on first use. The
/// write lock makes concurrent first stores converge on one key.
pub(super) fn load_or_create() -> CredentialResult<[u8; 32]> {
    let path = store::credentials_dir().join(KEY_FILE);
    if let Some(key) = read(&path)? {
        return Ok(key);
    }
    store::with_write_lock(&path, || {
        if let Some(key) = read(&path)? {
            return Ok(key);
        }
        let mut key = [0u8; 32];
        os_random_bytes(&mut key).map_err(|error| {
            CredentialError::io(
                "master_key.random",
                "OS CSPRNG failed while creating credential master key",
                error,
            )
        })?;
        store::write_credential_atomic_unlocked_typed(&path, &hex::encode(key))?;
        Ok(key)
    })
}

fn read(path: &Path) -> CredentialResult<Option<[u8; 32]>> {
    match fs::read_to_string(path) {
        Ok(text) => decode(&text).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(CredentialError::io_at(
            "master_key.read",
            "failed to read credential master key",
            path,
            source,
        )),
    }
}

pub(super) fn decode(text: &str) -> CredentialResult<[u8; 32]> {
    let bytes = hex::decode(text.trim()).map_err(|_| {
        CredentialError::corrupt("master_key.decode", "credential master key is not valid hex")
    })?;
    bytes.try_into().map_err(|bytes: Vec<u8>| {
        CredentialError::corrupt(
            "master_key.decode",
            format!(
                "credential master key has invalid length {} (expected 32)",
                bytes.len()
            ),
        )
    })
}

/// Fill `buf` with cryptographically secure random bytes from the OS CSPRNG.
/// Returns the underlying syscall error on failure.
///
///   * Linux:   `getrandom(2)`
///   * macOS / BSD: `getentropy(3)` (limited to 256 bytes per call)
///   * Other Unix: `/dev/urandom` blocking read
pub(crate) fn os_random_bytes(buf: &mut [u8]) -> Result<(), std::io::Error> {
    #[cfg(target_os = "linux")]
    {
        let mut filled = 0;
        while filled < buf.len() {
            let ret = unsafe {
                libc::getrandom(
                    buf[filled..].as_mut_ptr() as *mut libc::c_void,
                    buf.len() - filled,
                    0,
                )
            };
            if ret > 0 {
                filled += ret as usize;
                continue;
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        Ok(())
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    {
        for chunk in buf.chunks_mut(256) {
            let ret =
                unsafe { libc::getentropy(chunk.as_mut_ptr() as *mut libc::c_void, chunk.len()) };
            if ret != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        return Ok(());
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    )))]
    {
        use std::io::Read;
        let mut f = std::fs::File::open("/dev/urandom")?;
        f.read_exact(buf)?;
        Ok(())
    }
}

/// Generate a random 12-byte nonce using the OS CSPRNG.
///
/// Returns an error if the CSPRNG syscall fails — there is no safe fallback. AES-GCM
/// catastrophically loses confidentiality and authenticity if a (key, nonce)
/// pair is reused, and the legacy fallback path (`now_nanos || counter`)
/// trivially collided across process restarts and across cooperating
/// processes. Failing loudly is the correct behaviour.
pub(super) fn generate_nonce() -> CredentialResult<[u8; 12]> {
    let mut nonce = [0u8; 12];
    os_random_bytes(&mut nonce).map_err(|error| {
        CredentialError::io(
            "nonce.random",
            "OS CSPRNG failed; refusing predictable nonce",
            error,
        )
    })?;
    Ok(nonce)
}
