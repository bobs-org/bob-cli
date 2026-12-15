//! Short OS file locks: one per subject store, one per reading copy.

use std::{
    fs::{self, File, OpenOptions},
    path::Path,
    time::{Duration, Instant},
};

use fs2::FileExt;
use sha2::{Digest, Sha256};

use super::layout::{Layout, LOCK_FILE};

/// How long a second writer waits for another one to finish publishing.
const LOCK_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LockError {
    /// Another writer still holds the subject's store after the wait.
    Busy(String),
    Failed(String),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy(message) | Self::Failed(message) => {
                formatter.write_str(message)
            }
        }
    }
}

/// Held while one writer checks the latest version and publishes, or while
/// one reading copy renders. Closing the file releases the OS lock.
pub(crate) struct StoreLock {
    _file: File,
}

/// Serialize "check the latest version, then publish" for one subject. The
/// lock is an OS file lock, so a killed process never leaves it held. It is
/// short: nothing renders while it is taken.
pub(crate) fn lock_subject(
    bob_dir: &Path,
    layout: Layout,
    subject: &str,
) -> Result<StoreLock, LockError> {
    lock_subject_waiting(bob_dir, layout, subject, LOCK_WAIT)
}

pub(super) fn lock_subject_waiting(
    bob_dir: &Path,
    layout: Layout,
    subject: &str,
    wait: Duration,
) -> Result<StoreLock, LockError> {
    let failed = |error: std::io::Error| {
        LockError::Failed(format!("lock snapshot store: {error}"))
    };
    let parent = layout
        .subject_store(bob_dir, subject)
        .map_err(LockError::Failed)?;
    fs::create_dir_all(&parent).map_err(failed)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(parent.join(LOCK_FILE))
        .map_err(failed)?;
    let started = Instant::now();
    loop {
        match file.try_lock_exclusive() {
            Ok(()) => return Ok(StoreLock { _file: file }),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() >= wait {
                    return Err(LockError::Busy(format!(
                        "snapshot store {} is busy",
                        parent.display()
                    )));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(failed(error)),
        }
    }
}

/// Keep only one reading-copy render active for a version on this host.
/// This lock lives in bob-cli's machine-local state, never in the synced
/// write-once archive.
pub(crate) fn lock_reading(
    bob_dir: &Path,
    layout: Layout,
    subject: &str,
    id: &str,
) -> Result<StoreLock, LockError> {
    let vault = bob_dir.canonicalize().map_err(|error| {
        LockError::Failed(format!("resolve vault for reading lock: {error}"))
    })?;
    let identity = format!("{}\0{subject}\0{id}", vault.display());
    let digest = hex::encode(Sha256::digest(identity.as_bytes()));
    let directory = crate::native::env::bob_cli_state_dir()
        .join(layout.reading_lock_directory());
    let file = crate::native::env::create_state_lock_file(
        &directory,
        &format!("{digest}.lock"),
    )
    .map_err(|error| {
        LockError::Failed(format!("open reading-copy lock: {error}"))
    })?;
    match file.try_lock_exclusive() {
        Ok(()) => Ok(StoreLock { _file: file }),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            Err(LockError::Busy(format!(
                "reading copy for {id} is already being made on this host"
            )))
        }
        Err(error) => Err(LockError::Failed(format!(
            "lock reading copy for {id}: {error}"
        ))),
    }
}
