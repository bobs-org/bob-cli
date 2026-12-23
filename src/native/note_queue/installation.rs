//! Which machine this is, as far as the note queue is concerned.
//!
//! The Mac's host name changes with the network it is on, so the right to
//! make queued changes belongs to a random ID that never leaves this
//! machine's state directory except inside its own enrollment. The ID exists
//! only where somebody ran `bob vault-sync enroll`. Nothing else gives a
//! machine that right, least of all being absent from `notes.servers`.

use std::{
    collections::hash_map::RandomState,
    fs,
    hash::{BuildHasher as _, Hasher as _},
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::native::{
    agents::store::atomic_write, conflict_journal::short_id, env as bob_env,
    kept_versions::sha256_hex,
};

#[derive(Debug, Serialize, Deserialize)]
struct Installation {
    v: u64,
    installation: String,
}

/// One file per vault, so a scratch copy of the vault is another machine.
fn file(vault: &Path) -> io::Result<PathBuf> {
    let vault = fs::canonicalize(vault)?;
    let name = sha256_hex(vault.to_string_lossy().as_bytes());
    Ok(bob_env::bob_cli_state_dir()
        .join("note-queue")
        .join(format!("{name}.json")))
}

/// This machine's ID, or `None` when nobody enrolled it.
pub(in crate::native) fn read(vault: &Path) -> io::Result<Option<String>> {
    let file = file(vault)?;
    match fs::read(&file) {
        Ok(bytes) => serde_json::from_slice::<Installation>(&bytes)
            .map(|found| Some(found.installation))
            .map_err(|error| {
                io::Error::other(format!("{}: {error}", file.display()))
            }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// This machine's ID, made now if there is none.
pub(in crate::native) fn read_or_create(vault: &Path) -> io::Result<String> {
    if let Some(known) = read(vault)? {
        return Ok(known);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    // The hasher's keys are the standard library's source of randomness.
    let random = [RandomState::new(), RandomState::new()]
        .map(|state| state.build_hasher().finish());
    let installation = short_id(
        "i",
        &format!(
            "{now} {random:?} {} {}",
            std::process::id(),
            vault.display()
        ),
    );
    let text = serde_json::to_string(&Installation {
        v: 1,
        installation: installation.clone(),
    })
    .map_err(io::Error::other)?;
    atomic_write(&file(vault)?, &format!("{text}\n"))?;
    Ok(installation)
}
