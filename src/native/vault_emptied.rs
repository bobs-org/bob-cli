//! Restore tracked Markdown notes truncated to 0 bytes instead of committing them.
//!
//! A 0-byte working-tree file with a non-empty `HEAD` blob is almost always a
//! torn write (Obsidian's in-place adapter cut off mid-save), not an intentional
//! blank. Vault-sync restores the `HEAD` bytes, logs the event, and records a
//! `restored_emptied` clobber row instead of committing the empty blob.

use std::{
    path::{Component, Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};

use super::{ob::ChildEnv, projects};

/// How long after an mtime a 0-byte note is given to refill before it counts.
pub(crate) const SETTLE_GRACE: Duration = Duration::from_secs(3);
const SETTLE_POLL: Duration = Duration::from_millis(250);

/// The well-known empty blob SHA-1.
pub(crate) const EMPTY_BLOB_ID: &str =
    "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";

#[derive(Debug, Clone)]
pub(crate) struct EmptiedHit {
    pub path: PathBuf,
    pub head_bytes: Vec<u8>,
}

/// Status-code + path prefilter. Mirrors the clobber candidate codes so only
/// modified tracked paths reach the content checks.
pub(crate) fn is_emptied_candidate(code: &str, path: &Path) -> bool {
    if !matches!(code, " M" | "M " | "MM") {
        return false;
    }
    is_emptied_scan_path(path)
}

/// Path prefilter: Markdown notes outside `_conflicts/`. Canonical daily
/// notes, `done/`, and every other directory stay in scope.
pub(crate) fn is_emptied_scan_path(path: &Path) -> bool {
    if !projects::is_markdown_file(path) {
        return false;
    }
    !path.components().any(|component| match component {
        Component::Normal(name) => name == "_conflicts",
        _ => false,
    })
}

/// Content check: working tree is exactly 0 bytes while `HEAD` is non-empty.
/// Whitespace-only files have nonzero size and stay out of scope; deleting a
/// note (missing file) is legitimate and stays out too.
pub(crate) fn is_emptied_content(
    work_bytes: Option<&[u8]>,
    head_bytes: &[u8],
) -> bool {
    match work_bytes {
        Some(bytes) => bytes.is_empty() && !head_bytes.is_empty(),
        None => false,
    }
}

/// Outcome of waiting out the settle grace for one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettleOutcome {
    StillEmpty,
    Refilled,
    Missing,
}

/// Wait until `SETTE_GRACE` has passed since the file's mtime, polling so a
/// note that refills mid-grace is treated as a normal change.
fn settle_path(vault: &Path, path: &Path) -> SettleOutcome {
    loop {
        let full = vault.join(path);
        let metadata = match std::fs::metadata(&full) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return SettleOutcome::Missing;
            }
            Err(_) => return SettleOutcome::Missing,
        };
        let len = metadata.len();
        if len != 0 {
            return SettleOutcome::Refilled;
        }
        let mtime = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let age = SystemTime::now()
            .duration_since(mtime)
            .unwrap_or(Duration::ZERO);
        if age >= SETTLE_GRACE {
            // Re-check size immediately before acting; a refill that landed
            // between the metadata read and now still counts as refilled.
            match std::fs::metadata(&full).map(|metadata| metadata.len()) {
                Ok(0) => return SettleOutcome::StillEmpty,
                Ok(_) => return SettleOutcome::Refilled,
                Err(_) => return SettleOutcome::Missing,
            }
        }
        thread::sleep(SETTLE_POLL);
    }
}

/// Detect 0-byte notes among prefiltered candidates. Files that refill during
/// the grace are skipped so they commit normally.
pub(crate) fn detect_emptied(
    vault: &Path,
    child_env: &ChildEnv,
    candidates: &[PathBuf],
) -> Result<Vec<EmptiedHit>, String> {
    let mut hits = Vec::new();
    for path in candidates {
        let Some(hit) = inspect_candidate(vault, child_env, path)? else {
            continue;
        };
        hits.push(hit);
    }
    hits.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(hits)
}

fn inspect_candidate(
    vault: &Path,
    child_env: &ChildEnv,
    path: &Path,
) -> Result<Option<EmptiedHit>, String> {
    let work_path = vault.join(path);
    let work_bytes = match std::fs::read(&work_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => {
            return Err(format!(
                "failed to read {}: {error}",
                display_path(path)
            ));
        }
    };
    let head_bytes =
        match super::vault_clobber::git_head_blob(vault, child_env, path) {
            Ok(bytes) => bytes,
            Err(_) => return Ok(None),
        };
    if !is_emptied_content(Some(&work_bytes), &head_bytes) {
        return Ok(None);
    }
    match settle_path(vault, path) {
        SettleOutcome::StillEmpty => {}
        SettleOutcome::Refilled | SettleOutcome::Missing => return Ok(None),
    }
    // Re-read HEAD after the grace so a concurrent amend cannot restore
    // stale bytes; a missing or newly-empty HEAD means no hit.
    let head_bytes =
        match super::vault_clobber::git_head_blob(vault, child_env, path) {
            Ok(bytes) => bytes,
            Err(_) => return Ok(None),
        };
    if head_bytes.is_empty() {
        return Ok(None);
    }
    // Final size gate immediately before acting.
    match std::fs::metadata(&work_path).map(|metadata| metadata.len()) {
        Ok(0) => Ok(Some(EmptiedHit {
            path: path.to_path_buf(),
            head_bytes,
        })),
        _ => Ok(None),
    }
}

/// Settle one path for the post-stage backstop. Returns the outcome so the
/// caller can re-stage refilled notes or restore still-empty ones.
pub(crate) fn settle_backstop_path(vault: &Path, path: &Path) -> SettleOutcome {
    settle_path(vault, path)
}

pub(crate) fn is_still_empty_outcome(outcome: SettleOutcome) -> bool {
    outcome == SettleOutcome::StillEmpty
}

pub(crate) fn is_refilled_outcome(outcome: SettleOutcome) -> bool {
    outcome == SettleOutcome::Refilled
}

fn display_path(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn markdown_is_flagged_non_markdown_is_not() {
        assert!(is_emptied_scan_path(Path::new("note.md")));
        assert!(!is_emptied_scan_path(Path::new("data.json")));
        assert!(!is_emptied_scan_path(Path::new(
            ".obsidian/plugins/linter/data.json"
        )));
        assert!(!is_emptied_scan_path(Path::new("photo.png")));
    }

    #[test]
    fn conflicts_dir_is_excluded() {
        assert!(!is_emptied_scan_path(Path::new("_conflicts/note.md")));
        assert!(!is_emptied_scan_path(Path::new(
            "_conflicts/2026/20261220.athena-20261220.md"
        )));
    }

    #[test]
    fn canonical_daily_note_is_included() {
        assert!(is_emptied_scan_path(Path::new("2026/20261220.md")));
        assert!(is_emptied_candidate(" M", Path::new("2026/20261220.md")));
    }

    #[test]
    fn empty_head_produces_no_hit() {
        assert!(!is_emptied_content(Some(b""), b""));
        assert!(!is_emptied_content(Some(b""), &[]));
    }

    #[test]
    fn whitespace_only_produces_no_hit() {
        assert!(!is_emptied_content(Some(b"   \n"), b"head\n"));
        assert!(!is_emptied_content(Some(b"\n"), b"head\n"));
        assert!(is_emptied_content(Some(b""), b"head\n"));
    }

    #[test]
    fn only_modified_codes_are_candidates() {
        let path = PathBuf::from("note.md");
        assert!(is_emptied_candidate(" M", &path));
        assert!(is_emptied_candidate("M ", &path));
        assert!(is_emptied_candidate("MM", &path));
        assert!(!is_emptied_candidate(" D", &path));
        assert!(!is_emptied_candidate("D ", &path));
        assert!(!is_emptied_candidate("??", &path));
        assert!(!is_emptied_candidate("A ", &path));
    }
}
