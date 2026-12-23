//! The write for callers that already hold `bob_sync.lock`.
//!
//! `run` takes that lock and syncs, so nothing that runs inside a sync, or
//! that has to plan and write under one lock, can use it. [`commit_locked`]
//! takes exact bytes, binary files and journals included, and lands them all
//! in one commit or not at all.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Component, Path},
};

use super::{
    guarded::{self, After, FailureKind, FileWrite},
    has_pending, refuse_agent_requests, TxnFailure,
};
use crate::native::{
    highlights_ref::overwrite::recovery::refuse_sync_if_overwrite_pending, ob,
};

/// Git's markers of an operation that is only half done. A scoped commit
/// would fail during most of them, and would derail a rebase.
const UNFINISHED_OPERATIONS: [&str; 5] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "rebase-merge",
    "rebase-apply",
];

const READ_AGAIN: &str = "read the latest files and try again";

/// One file in a locked change: its exact bytes before and after. `None`
/// means the file is absent, so `None` before creates it and `None` after
/// deletes it. The caller read `before` while it held the lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileChange {
    /// Vault-relative and `/`-joined.
    pub(crate) path: String,
    pub(crate) before: Option<Vec<u8>>,
    pub(crate) after: Option<Vec<u8>>,
    /// Commit the file even when the vault ignores it. A journal needs this:
    /// the vault ignores every kind of file its `.gitignore` does not name.
    pub(crate) force_add: bool,
}

impl FileChange {
    /// Append `lines` to a journal, which may not exist yet. A last line that
    /// a crash cut short is closed first, so it cannot swallow the new ones.
    pub(crate) fn append(
        vault: &Path,
        path: &str,
        lines: &str,
    ) -> io::Result<Self> {
        let before = match fs::read(vault.join(path)) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let mut after = before.clone().unwrap_or_default();
        if after.last().is_some_and(|last| *last != b'\n') {
            after.push(b'\n');
        }
        after.extend_from_slice(lines.as_bytes());
        Ok(Self {
            path: path.to_string(),
            before,
            after: Some(after),
            force_add: true,
        })
    }
}

/// Write `files` and commit exactly those paths as one change. Returns the
/// commit.
///
/// The caller holds `bob_sync.lock` and called `recover_pending` before it
/// read the files. Everything else in the vault, dirty or staged, stays as it
/// is. An uncommitted edit in one of `files` is part of its `before`, so it
/// joins the commit. A file whose bytes do not change is only checked.
///
/// The bytes are written as given. A caller that edits a note by rule and not
/// for Bryan carries its review digests itself, as `run` does.
///
/// On failure every file is put back, except one that someone saved in the
/// meantime, which keeps that save and is named in the message. After a crash
/// the next `recover_pending`, which every vault sync runs first, either finds
/// the commit or puts everything back.
///
/// Failure codes: `stale_note` when a file no longer holds `before`,
/// `unsafe_path`, `git_busy` during an unfinished merge or rebase,
/// `recovery_pending`, `not_a_worktree`, `agent_request_refused`, `io`, and
/// `verify_failed`.
pub(crate) fn commit_locked(
    vault: &Path,
    child_env: &ob::ChildEnv,
    message: &str,
    files: Vec<FileChange>,
) -> Result<String, TxnFailure> {
    let files = checked(vault, child_env, files)?;
    guarded::write_and_commit(
        &guarded::Write {
            vault,
            child_env,
            message,
            files: &files,
            exact: true,
        },
        || Ok(Vec::new()),
        || Ok(()),
    )
    .map(|committed| committed.sha)
    .map_err(describe)
}

/// Write `files` as one change and leave it to the next sync to commit it.
///
/// The files, the lock and the failures are as in [`commit_locked`]. A crash
/// before this returns means that nothing was written, once the next
/// `recover_pending` has put everything back. So whoever reads one of these
/// files as part of the whole recovers first.
pub(crate) fn write_locked(
    vault: &Path,
    child_env: &ob::ChildEnv,
    name: &str,
    files: Vec<FileChange>,
) -> Result<(), TxnFailure> {
    let files = checked(vault, child_env, files)?;
    guarded::write_only(&guarded::Write {
        vault,
        child_env,
        message: name,
        files: &files,
        exact: true,
    })
    .map_err(describe)
}

/// The files that change, once nothing speaks against writing them.
fn checked(
    vault: &Path,
    child_env: &ob::ChildEnv,
    files: Vec<FileChange>,
) -> Result<Vec<FileWrite>, TxnFailure> {
    let mut seen = BTreeSet::new();
    for file in &files {
        check_path(vault, &file.path).map_err(unsafe_path)?;
        if !seen.insert(file.path.as_str()) {
            return Err(unsafe_path(format!("{} is listed twice", file.path)));
        }
    }
    refuse_unready_vault(vault, child_env)?;

    let mut files = files
        .into_iter()
        .map(|file| FileWrite {
            path: file.path,
            before: file.before,
            after: file.after.map_or(After::Absent, After::Bytes),
            force_add: file.force_add,
        })
        .collect::<Vec<_>>();
    if let Some(path) = guarded::first_stale(vault, &files) {
        return Err(stale(path, ""));
    }
    files.retain(|file| match &file.after {
        After::Bytes(after) => file.before.as_ref() != Some(after),
        After::Absent | After::Trash => file.before.is_some(),
    });
    if files.is_empty() {
        return Err(TxnFailure::new(
            "verify_failed",
            "the change leaves every file as it is",
            None::<String>,
        ));
    }
    refuse_agent_requests(vault, &files)?;
    Ok(files)
}

fn describe(failure: guarded::Failure) -> TxnFailure {
    let mut rollback = guarded::rollback_note(&failure.left);
    if let Some(problem) = failure.index_problem {
        rollback
            .push_str(&format!("; could not restore the Git index: {problem}"));
    }
    let failed = |message: String| {
        TxnFailure::new(
            "verify_failed",
            format!("{message}{rollback}"),
            Some("nothing was committed; check the vault and try again"),
        )
    };
    match failure.kind {
        FailureKind::Refused(failure) => failure,
        FailureKind::Stale(path) => stale(&path, &rollback),
        FailureKind::Unsafe(message) => {
            unsafe_path(format!("{message}{rollback}"))
        }
        FailureKind::Write(message)
        | FailureKind::PostWrite(message)
        | FailureKind::Verify(message) => failed(message),
        FailureKind::NothingCommitted => {
            failed("Git found nothing to commit".to_string())
        }
        FailureKind::Commit(error) => {
            failed(format!("Git commit failed: {error}"))
        }
        #[cfg(test)]
        FailureKind::Crash => super::crash_injected(),
    }
}

fn stale(path: &str, rollback: &str) -> TxnFailure {
    TxnFailure::new(
        "stale_note",
        format!("{path} changed since it was read{rollback}"),
        Some(READ_AGAIN),
    )
}

fn unsafe_path(message: String) -> TxnFailure {
    TxnFailure::new("unsafe_path", message, None::<String>)
}

/// Whether [`commit_locked`] would write to this path at all. Ask before
/// reading a path that came from another machine.
pub(crate) fn check_path(vault: &Path, path: &str) -> Result<(), String> {
    refuse_escape(path).and_then(|()| guarded::refuse_links(vault, path))
}

/// Accept only a plain `folder/note.md` path that stays inside the vault and
/// out of any Git directory.
fn refuse_escape(path: &str) -> Result<(), String> {
    let is_plain = !path.contains('\0')
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
        // The Mac's file system does not tell `.GIT` from `.git`.
        && !path
            .split(['/', '\\'])
            .any(|part| part.eq_ignore_ascii_case(".git"));
    if is_plain {
        Ok(())
    } else {
        Err(format!("{path:?} is not a path inside the vault"))
    }
}

/// Refuse while a commit would land on top of something half done, or move
/// `HEAD` away from where an interrupted write has to be recovered.
fn refuse_unready_vault(
    vault: &Path,
    child_env: &ob::ChildEnv,
) -> Result<(), TxnFailure> {
    ob::verify_bob_worktree(vault, child_env).map_err(|message| {
        TxnFailure::new(
            "not_a_worktree",
            message,
            Some("initialize or open the Bob vault as a Git worktree"),
        )
    })?;
    refuse_sync_if_overwrite_pending(vault).map_err(|message| {
        TxnFailure::new("recovery_pending", message, None::<String>)
    })?;
    if has_pending(vault)? {
        return Err(TxnFailure::new(
            "recovery_pending",
            "an interrupted vault rewrite is pending",
            Some("run bob vault-sync on this host to recover it"),
        ));
    }
    let busy = |message: String| {
        TxnFailure::new(
            "git_busy",
            message,
            Some("run bob vault-sync on this host, then try again"),
        )
    };
    let mut command = ob::git_command(vault, child_env);
    command.arg("rev-parse");
    for marker in UNFINISHED_OPERATIONS {
        command.args(["--git-path", marker]);
    }
    // Fails before the first commit, which a rollback could not return to.
    command.arg("HEAD");
    let output = command.output().map_err(|error| {
        TxnFailure::new(
            "io",
            format!("could not inspect the vault's Git state: {error}"),
            Some("check Git availability and try again"),
        )
    })?;
    if !output.status.success() {
        return Err(busy(format!(
            "could not read the vault's Git state: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let paths = String::from_utf8_lossy(&output.stdout).into_owned();
    let unfinished = UNFINISHED_OPERATIONS
        .iter()
        .zip(paths.lines())
        .find(|(_, path)| vault.join(path).exists());
    match unfinished {
        Some((marker, _)) => Err(busy(format!(
            "the vault has an unfinished Git operation ({marker})"
        ))),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "locked_tests.rs"]
mod tests;
