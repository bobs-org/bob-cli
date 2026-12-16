//! Same-day names for queued vault-note prints.
//!
//! A vault-note print names its PDF `<note-stem>_<YYMMDD>`, so two prints of
//! one note on one day want the same name. Once the first is filed, the
//! second reads it again as `<stem>__vN`. While the first PDF still waits in
//! `xlib/`, an explicit `bob ref create -f` replaces it and says so, while a
//! snapshot print keeps it and takes the next `<stem>__vN` (see
//! [`super::recapture::queued_reread`]).
//!
//! Choosing a name and installing the PDF under it happen seconds apart,
//! with the render in between. The names lock spans both, so two prints of
//! one stem on this host can't pick the same free name. It is an OS file
//! lock in bob-cli's machine-local state, like the queue it guards, so a
//! killed process never leaves it held.

use std::fs;
use std::time::{Duration, Instant};

use fs2::FileExt;
use sha2::{Digest, Sha256};

use super::{bob_env, CommandError, Config};

/// How long a print waits for another print of the same stem to install
/// its PDF. A render takes seconds; an album takes longer.
const LOCK_WAIT: Duration = Duration::from_secs(300);
const LOCK_POLL: Duration = Duration::from_millis(50);

/// What a print does when its same-day name holds a queued PDF of the
/// same reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QueuedNames {
    /// `bob ref create -f`: replace the queued PDF, as documented, and
    /// print `replaced queued <path>`.
    Replace,
    /// Snapshot prints: never replace it; take the next `<stem>__vN`.
    Reserve,
}

/// Held from choosing a print's name until its PDF is installed.
#[derive(Debug)]
pub(super) struct NamesLock {
    _file: fs::File,
}

/// Take the names lock for `stem` in this vault, waiting while another
/// print of the same stem holds it.
pub(super) fn lock(
    config: &Config,
    stem: &str,
) -> Result<NamesLock, CommandError> {
    lock_waiting(config, stem, LOCK_WAIT)
}

fn lock_waiting(
    config: &Config,
    stem: &str,
    wait: Duration,
) -> Result<NamesLock, CommandError> {
    let vault = config
        .bob_dir
        .canonicalize()
        .unwrap_or_else(|_| config.bob_dir.clone());
    let identity = format!("{}\0{}", vault.display(), stem.to_lowercase());
    let digest = hex::encode(Sha256::digest(identity.as_bytes()));
    let directory = bob_env::bob_cli_state_dir().join("ref").join("names");
    let file =
        bob_env::create_state_lock_file(&directory, &format!("{digest}.lock"))
            .map_err(|error| {
                CommandError::new(format!(
                    "open the name lock for {stem}: {error}"
                ))
            })?;
    let started = Instant::now();
    loop {
        match file.try_lock_exclusive() {
            Ok(()) => return Ok(NamesLock { _file: file }),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() >= wait {
                    return Err(CommandError::new(format!(
                        "another print of {stem} is still running on this host; try again when it finishes"
                    ))
                    .with_code("name_busy"));
                }
                std::thread::sleep(LOCK_POLL);
            }
            Err(error) => {
                return Err(CommandError::new(format!(
                    "lock the name {stem}: {error}"
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn config(root: &Path) -> Config {
        Config {
            bob_dir: root.to_path_buf(),
            lib_dir: root.join("lib"),
            ref_dir: root.join("ref"),
            xlib_dir: root.join("xlib"),
        }
    }

    #[test]
    fn one_stem_is_named_by_one_print_at_a_time() {
        let scratch: PathBuf = std::env::temp_dir()
            .join(format!("bob-cli-names-lock-{}", std::process::id()));
        let vault = scratch.join("vault");
        let state = scratch.join("state");
        fs::create_dir_all(&vault).unwrap();
        let _guard = crate::native::env::TestEnvGuard::set(&[(
            "XDG_STATE_HOME",
            Some(state.as_os_str()),
        )]);
        let config = config(&vault);

        let held = lock(&config, "post_261213").expect("first lock");
        let busy =
            lock_waiting(&config, "POST_261213", Duration::from_millis(100))
                .expect_err("the same stem waits, whatever its case");
        assert_eq!(busy.code, Some("name_busy"));
        assert!(busy.message.contains("POST_261213"), "{}", busy.message);
        lock_waiting(&config, "other_261213", Duration::ZERO)
            .expect("another stem is free");

        drop(held);
        // A subprocess another test forks at this instant can inherit the
        // flock'd descriptor until its exec closes it, so the release can
        // land a few microseconds after `drop`. Wait briefly, never forever.
        lock_waiting(&config, "post_261213", Duration::from_secs(5))
            .expect("free again once the first print installs");
        let _ = fs::remove_dir_all(&scratch);
    }
}
