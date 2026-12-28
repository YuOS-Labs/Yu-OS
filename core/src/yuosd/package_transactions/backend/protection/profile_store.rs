//! Loads and saves the component expectations in `/var/lib/yuos/lifecycle`.
//!
//! Loading never changes anything on disk. The caller serializes each whole
//! load-change-save cycle and protects the parent directory. An error means the protection
//! state is unknown; it never means that nothing was recorded.

use std::fs::{self, Metadata, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::expectations::{check_transaction, Profile};
use crate::agent::util::{atomic_write_with_fsync, ensure_durable_private_dir, sync_dir};

const RECORD: &str = "profile.json";
/// Written after the first record, so a record that is missing later is known to be lost.
const MARKER: &str = "initialized";
const MARKER_CONTENT: &[u8] = b"initialized\n";
/// Followed by a unique suffix.
const EVIDENCE: &str = "profile.json.damaged-";
/// The largest record `Profile::decode` accepts.
const MAX_RECORD: usize = 2 * 1024 * 1024;

/// How the loaded profile relates to what is on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// Nothing was ever saved.
    New,
    Ready,
    /// The record is valid, but the initialized marker is missing or unusable.
    Interrupted,
    /// A record existed but is lost or unusable. The profile is `Profile::unconfirmed`.
    Damaged,
}

pub(crate) struct Store {
    directory: PathBuf,
    uid: u32,
}

impl Store {
    pub(crate) fn system() -> Self {
        Self::at(PathBuf::from("/var/lib/yuos/lifecycle"), 0)
    }

    pub(super) fn at(directory: PathBuf, uid: u32) -> Self {
        Self { directory, uid }
    }

    pub(crate) fn load(&self) -> Result<(Profile, Origin), String> {
        if !self.directory_exists()? {
            return Ok((Profile::default(), Origin::New));
        }
        // `save` writes the marker last. Reading it first means a load during the first
        // save cannot mistake the new record for a lost one.
        let marker = self.read(MARKER, MARKER_CONTENT.len())?;
        let Some(record) = self.read(RECORD, MAX_RECORD)? else {
            return Ok(if marker.is_some() || !self.evidence()?.is_empty() {
                (Profile::unconfirmed(), Origin::Damaged)
            } else {
                (Profile::default(), Origin::New)
            });
        };
        Ok(match Profile::decode(&record) {
            Err(_) => (Profile::unconfirmed(), Origin::Damaged),
            Ok(profile) if marker.as_deref() == Some(MARKER_CONTENT) => (profile, Origin::Ready),
            Ok(profile) => (profile, Origin::Interrupted),
        })
    }

    /// After an error the new record may already be visible, so load again before deciding
    /// what to do next.
    pub(crate) fn save(&self, profile: &Profile) -> Result<(), String> {
        let data = profile.encode()?;
        // Otherwise the new files would belong to someone `load` does not trust.
        if unsafe { libc::geteuid() } != self.uid {
            return Err(format!(
                "Component expectations can only be saved by UID {}",
                self.uid
            ));
        }

        // Check everything that would be replaced before changing anything.
        let mut damaged = None;
        if self.directory_exists()? {
            self.read(MARKER, MARKER_CONTENT.len())?;
            damaged = self
                .read(RECORD, MAX_RECORD)?
                .filter(|record| Profile::decode(record).is_err());
            if damaged
                .as_ref()
                .is_some_and(|record| record.len() > MAX_RECORD)
            {
                return Err(format!(
                    "{} is damaged and too large to preserve; move it away to continue",
                    self.directory.join(RECORD).display()
                ));
            }
        } else {
            // The helper below would also create missing parents, with the wrong mode.
            let parent = self.directory.parent().ok_or("Invalid state directory")?;
            let metadata =
                fs::symlink_metadata(parent).map_err(|error| failed("inspect", parent, error))?;
            if !metadata.is_dir() {
                return Err(format!("{} is not a directory", parent.display()));
            }
        }
        ensure_durable_private_dir(&self.directory)
            .map_err(|error| failed("prepare", &self.directory, error))?;

        if let Some(record) = damaged {
            self.preserve(&record)?;
        }
        for (name, content) in [(RECORD, data.as_slice()), (MARKER, MARKER_CONTENT)] {
            let path = self.directory.join(name);
            atomic_write_with_fsync(&path, content)
                .map_err(|error| failed("save", &path, error))?;
        }
        Ok(())
    }

    /// Records, before dispatch, that `transaction` is about to install every listed
    /// package, as `Profile::begin_batch` describes.
    ///
    /// The caller holds the lock from before this call until `finish_install` returns,
    /// and has already completed the component scan, so the saved record is `Ready`. Any
    /// error means the installation must not be dispatched. After an error the new record
    /// may already be visible, so load again before deciding what to do next.
    pub(crate) fn begin_install(
        &self,
        transaction: &str,
        providers: &[(&str, &[&str])],
    ) -> Result<(), String> {
        self.change(
            "The package installation cannot be recorded in the component expectations",
            |profile| profile.begin_batch(transaction, providers),
        )
    }

    /// Ends the batch that `begin_install` recorded, under the same lock.
    ///
    /// `verified_unchanged` must be true only if it is proven that the whole batch changed
    /// nothing; files or processes that look untouched are not proof. Otherwise the
    /// protection stays. An error ends nothing: the batch is still unfinished unless a
    /// failed write already became visible, so load again before deciding what to do next.
    pub(crate) fn finish_install(
        &self,
        transaction: &str,
        verified_unchanged: bool,
    ) -> Result<(), String> {
        self.change(
            "The component expectations have no such unfinished package installation",
            |profile| profile.finish_batch(transaction, verified_unchanged),
        )
    }

    /// Ends the batch that `begin_install` recorded for `transaction`, if it is still
    /// unfinished, and returns whether it was. Otherwise nothing is written, whatever other
    /// transaction is unfinished. For recovery, which cannot know whether an earlier attempt
    /// already ended the batch. Everything else is as for `finish_install`.
    ///
    /// `Ok` in either case means the batch is durably over, so the caller may then drop its
    /// own evidence of it. After an error the caller must keep that evidence.
    pub(crate) fn finish_if_pending(
        &self,
        transaction: &str,
        verified_unchanged: bool,
    ) -> Result<bool, String> {
        // Checked before anything is read.
        check_transaction(transaction)?;
        if self.load_ready()?.pending_for(transaction).is_empty() {
            // An earlier save may have failed after its rename, and then a power loss could
            // still bring the batch back. File contents are synced before every rename, so
            // syncing the directory makes the record that was just read durable.
            sync_dir(&self.directory).map_err(|_| {
                "Cannot confirm the component expectations; read them again before continuing"
            })?;
            return Ok(false);
        }
        self.finish_install(transaction, verified_unchanged)?;
        Ok(true)
    }

    /// Loads once, and saves once only if the saved record is `Ready` and `change`
    /// succeeds. The errors are fixed text: the underlying ones name paths and input.
    fn change(
        &self,
        refused: &str,
        change: impl FnOnce(&mut Profile) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut profile = self.load_ready()?;
        change(&mut profile).map_err(|_| refused)?;
        self.save(&profile).map_err(|_| {
            "Cannot save the component expectations; read them again before continuing".into()
        })
    }

    /// Its errors are fixed text, as for `change`.
    fn load_ready(&self) -> Result<Profile, String> {
        let (profile, origin) = self
            .load()
            .map_err(|_| "Cannot read the component expectations")?;
        if origin != Origin::Ready {
            return Err(
                "The component expectations are not ready for a package installation".into(),
            );
        }
        Ok(profile)
    }

    /// Copies the damaged record, which itself stays untouched until it is replaced.
    fn preserve(&self, record: &[u8]) -> Result<(), String> {
        // A save that failed later may have left this copy already. Read every copy, so that
        // an unreadable one is reported whatever order they are listed in.
        let mut preserved = false;
        for name in self.evidence()? {
            preserved |= self.read(&name, MAX_RECORD)?.as_deref() == Some(record);
        }
        if preserved {
            return Ok(());
        }
        let path = self
            .directory
            .join(format!("{EVIDENCE}{}", uuid::Uuid::new_v4().simple()));
        atomic_write_with_fsync(&path, record)
            .map_err(|error| failed("preserve the damaged record as", &path, error))
    }

    /// Names the preserved records. Any of them shows that a record once existed, even if
    /// both it and the marker are gone.
    fn evidence(&self) -> Result<Vec<String>, String> {
        let unreadable = |error| failed("list", &self.directory, error);
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.directory).map_err(unreadable)? {
            let name = entry.map_err(unreadable)?.file_name();
            if let Some(name) = name.to_str().filter(|name| name.starts_with(EVIDENCE)) {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }

    fn directory_exists(&self) -> Result<bool, String> {
        let Some(metadata) = inspect(&self.directory)? else {
            return Ok(false);
        };
        self.check(&self.directory, &metadata, metadata.is_dir())?;
        Ok(true)
    }

    /// Reads at most one byte more than `limit`, which is enough to see that a file is too
    /// large. Returns `None` only if the file does not exist.
    fn read(&self, name: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
        let path = self.directory.join(name);
        // Opening some special files has side effects, so look before opening.
        let Some(metadata) = inspect(&path)? else {
            return Ok(None);
        };
        self.check(&path, &metadata, metadata.is_file())?;

        let unreadable = |error| failed("read", &path, error);
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .map_err(unreadable)?;
        let metadata = file.metadata().map_err(unreadable)?;
        self.check(&path, &metadata, metadata.is_file())?;
        let mut content = Vec::new();
        file.take(limit as u64 + 1)
            .read_to_end(&mut content)
            .map_err(unreadable)?;
        Ok(Some(content))
    }

    fn check(&self, path: &Path, metadata: &Metadata, expected_type: bool) -> Result<(), String> {
        let problem = if !expected_type {
            "has the wrong file type"
        } else if metadata.uid() != self.uid {
            "has the wrong owner"
        } else if metadata.mode() & 0o022 != 0 {
            "is writable by other users"
        } else if metadata.is_file() && metadata.nlink() > 1 {
            // Another name may lie outside the protected directory.
            "is a hard link"
        } else {
            return Ok(());
        };
        Err(format!("{} {problem}", path.display()))
    }
}

/// Does not follow links. Returns `None` only if nothing is there.
fn inspect(path: &Path) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed("inspect", path, error)),
    }
}

fn failed(action: &str, path: &Path, error: std::io::Error) -> String {
    format!("Cannot {action} {}: {error}", path.display())
}

#[cfg(test)]
mod tests {
    include!(
        "../../../../../test/unit/yuosd/package_transactions/backend/protection/profile_store.rs"
    );
}

#[cfg(test)]
mod installation_tests {
    include!(
        "../../../../../test/unit/yuosd/package_transactions/backend/protection/installation.rs"
    );
}

#[cfg(test)]
mod settlement_tests {
    include!(
        "../../../../../test/unit/yuosd/package_transactions/backend/protection/settlement.rs"
    );
}
