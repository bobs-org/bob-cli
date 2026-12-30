//! Read a saved note by the vault-relative path that a task picker sent.
use std::{
    fs, io,
    path::{Component, Path},
};

use super::Refusal;

/// Read `note` once. A missing note means the picked task moved on.
pub(super) fn read(vault: &Path, note: &Path) -> Result<String, Refusal> {
    let refuse = |why: &dyn std::fmt::Display| Refusal {
        code: "read_failed",
        message: format!("Cannot read {}. {why}", note.display()),
    };
    let missing_or = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
            Refusal::task_changed()
        }
        _ => refuse(&error),
    };
    let inside = !note.as_os_str().is_empty()
        && note
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if !inside {
        return Err(refuse(&"The path must stay inside the vault."));
    }
    let root = vault.canonicalize().map_err(|error| refuse(&error))?;
    let path = root.join(note).canonicalize().map_err(missing_or)?;
    if !path.starts_with(&root) {
        return Err(refuse(&"A symlink leads outside the vault."));
    }
    fs::read_to_string(path).map_err(missing_or)
}
