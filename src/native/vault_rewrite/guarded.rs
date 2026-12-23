//! The guarded write and scoped commit behind every vault rewrite.
//!
//! [`write_and_commit`] persists a crash intent, looks at each file once more
//! right before changing it, commits exactly the paths it changed, and removes
//! the intent. Any failure puts back every file that still holds what was
//! written; a later save by someone else is left alone and reported. It works
//! on bytes, takes no lock, and never syncs: `run` and `commit_locked` own
//! those steps and the wording of failures.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
};

use serde::{Deserialize, Serialize};

use super::{
    committed_despite_error, git_head,
    recovery::{self, JournalAction, PersistedIntent},
    TxnFailure,
};
use crate::native::ob;

/// What a file becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum After {
    Bytes(Vec<u8>),
    Absent,
    /// Moved into the vault's `.trash/`.
    Trash,
}

/// One file to change: a vault-relative `/`-joined path, the exact bytes the
/// planner saw (`None` when the file was absent), and what it becomes.
#[derive(Debug, Clone)]
pub(super) struct FileWrite {
    pub(super) path: String,
    pub(super) before: Option<Vec<u8>>,
    pub(super) after: After,
    /// Commit the file even when the vault ignores it.
    pub(super) force_add: bool,
}

impl FileWrite {
    fn action(&self) -> JournalAction {
        match (&self.after, &self.before) {
            (After::Trash, _) => JournalAction::Trash,
            (After::Absent, _) => JournalAction::Delete,
            (After::Bytes(_), Some(_)) => JournalAction::Rewrite,
            (After::Bytes(_), None) => JournalAction::Create,
        }
    }

    fn after_bytes(&self) -> Option<&[u8]> {
        match &self.after {
            After::Bytes(bytes) => Some(bytes),
            After::Absent | After::Trash => None,
        }
    }
}

pub(super) struct Write<'a> {
    pub(super) vault: &'a Path,
    pub(super) child_env: &'a ob::ChildEnv,
    /// Commit subject, optionally followed by a blank line and a body.
    pub(super) message: &'a str,
    pub(super) files: &'a [FileWrite],
    /// Never write or restore through a symbolic link, and commit only while
    /// every file still holds exactly what was written.
    pub(super) exact: bool,
}

#[derive(Debug)]
pub(super) struct Committed {
    pub(super) sha: String,
    /// Why the commit could not be noted in the crash intent.
    pub(super) record_warning: Option<String>,
}

#[derive(Debug)]
pub(super) struct Failure {
    pub(super) kind: FailureKind,
    /// Files that could not be put back, and why.
    pub(super) left: Vec<String>,
    /// Why the index could not be put back.
    pub(super) index_problem: Option<String>,
}

#[derive(Debug)]
pub(super) enum FailureKind {
    /// Refused before the first write.
    Refused(TxnFailure),
    /// This path no longer holds what was planned for.
    Stale(String),
    /// A path that must not be written through.
    Unsafe(String),
    Write(String),
    PostWrite(String),
    Verify(String),
    NothingCommitted,
    Commit(String),
    #[cfg(test)]
    Crash,
}

impl From<FailureKind> for Failure {
    fn from(kind: FailureKind) -> Self {
        Self {
            kind,
            left: Vec::new(),
            index_problem: None,
        }
    }
}

/// The subject Git gives a commit with this message.
fn subject_of(message: &str) -> &str {
    message.lines().next().unwrap_or_default().trim_end()
}

/// `; rollback issues: …`, or nothing when every file was put back.
pub(super) fn rollback_note(left: &[String]) -> String {
    if left.is_empty() {
        String::new()
    } else {
        format!("; rollback issues: {}", left.join("; "))
    }
}

/// The first file that no longer matches its before-image, if any.
pub(super) fn first_stale<'a>(
    vault: &Path,
    files: &'a [FileWrite],
) -> Option<&'a str> {
    files
        .iter()
        .find(|file| !holds(&vault.join(&file.path), file.before.as_deref()))
        .map(|file| file.path.as_str())
}

/// Whether `path` holds exactly `bytes`, or is absent for `None`.
fn holds(path: &Path, bytes: Option<&[u8]>) -> bool {
    match bytes {
        Some(bytes) => fs::read(path).is_ok_and(|live| live == bytes),
        None => is_absent(path),
    }
}

fn is_absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| {
        matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        )
    })
}

/// Refuse a path that runs through a symbolic link or anything else that is
/// not a plain directory, or that names something other than a plain file.
/// Parts that do not exist yet are fine.
pub(super) fn refuse_links(vault: &Path, relative: &str) -> Result<(), String> {
    let mut current = vault.to_path_buf();
    let mut parts = Path::new(relative).components().peekable();
    while let Some(part) = parts.next() {
        current.push(part);
        let kind = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata.file_type(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(());
            }
            Err(error) => {
                return Err(format!("could not inspect {relative}: {error}"));
            }
        };
        let is_parent = parts.peek().is_some();
        if kind.is_symlink() {
            return Err(format!(
                "{relative} goes through the symbolic link {}",
                current.display()
            ));
        }
        if is_parent && !kind.is_dir() {
            return Err(format!(
                "{relative} is inside {}, which is not a folder",
                current.display()
            ));
        }
        if !is_parent && !kind.is_file() {
            return Err(format!("{relative} is not a plain file"));
        }
    }
    Ok(())
}

/// Write every file, run the hooks, and commit exactly the changed paths plus
/// the ones `post_write` returns.
///
/// A crash at any point leaves an intent that `recover_pending` either proves
/// committed or rolls back.
pub(super) fn write_and_commit(
    write: &Write<'_>,
    post_write: impl FnOnce() -> Result<Vec<PathBuf>, String>,
    verify: impl FnOnce() -> Result<(), String>,
) -> Result<Committed, Failure> {
    let (intent, base_head, index) = begin(write)?;
    let mut progress = Progress {
        applied: Vec::new(),
        index,
        staging: false,
    };
    match proceed(
        write,
        &intent,
        base_head.as_deref(),
        &mut progress,
        post_write,
        verify,
    ) {
        Ok(sha) => {
            // A crash from here on still proves the commit. Failing to note it
            // is harmless too: the next run proves it by subject and tree.
            let record_warning = recovery::record_commit(&intent.run_dir, &sha)
                .err()
                .map(|failure| failure.message);
            #[cfg(test)]
            reach(FaultPoint::Recorded)?;
            recovery::clear_intent(&intent.run_dir);
            Ok(Committed {
                sha,
                record_warning,
            })
        }
        #[cfg(test)]
        Err(FailureKind::Crash) => Err(FailureKind::Crash.into()),
        Err(kind) => {
            let index_problem = progress.staging.then(|| {
                progress.index.restore(write.vault, write.child_env).err()
            });
            let (left, retry) = roll_back(write, &intent, &progress.applied);
            // A file that failed to go back is retried from the intent, which
            // holds the only copy of its bytes.
            if !retry {
                recovery::clear_intent(&intent.run_dir);
            }
            Err(Failure {
                kind,
                left,
                index_problem: index_problem.flatten(),
            })
        }
    }
}

/// Persist the crash intent of a write that is about to start.
fn begin(
    write: &Write<'_>,
) -> Result<(PersistedIntent, Option<String>, IndexEntries), FailureKind> {
    let base_head = git_head(write.vault, write.child_env).ok();
    let paths = write
        .files
        .iter()
        .map(|file| PathBuf::from(&file.path))
        .collect::<Vec<_>>();
    let index = IndexEntries::read(write.vault, write.child_env, &paths)
        .map_err(|detail| {
            FailureKind::Refused(TxnFailure::new(
                "io",
                format!("could not read the vault index: {detail}"),
                Some("check the vault Git state and retry"),
            ))
        })?;
    let intent = recovery::persist_intent(&recovery::NewIntent {
        vault: write.vault,
        subject: subject_of(write.message),
        base_head: base_head.as_deref(),
        exact: write.exact,
        index: &index,
        files: &write
            .files
            .iter()
            .map(|file| recovery::PendingJournalFile {
                path: &file.path,
                action: file.action(),
                before_bytes: file.before.as_deref(),
                after_bytes: file.after_bytes(),
            })
            .collect::<Vec<_>>(),
    })
    .map_err(FailureKind::Refused)?;
    Ok((intent, base_head, index))
}

/// Write every file and commit nothing. The next sync does that.
///
/// The write is done once the intent is gone, so a crash at any point before
/// makes `recover_pending` put every file back.
pub(super) fn write_only(write: &Write<'_>) -> Result<(), Failure> {
    let (intent, _, index) = begin(write)?;
    let mut progress = Progress {
        applied: Vec::new(),
        index,
        staging: false,
    };
    match change_files(write, &intent, &mut progress) {
        Ok(()) => {
            recovery::clear_intent(&intent.run_dir);
            Ok(())
        }
        #[cfg(test)]
        Err(FailureKind::Crash) => Err(FailureKind::Crash.into()),
        Err(kind) => {
            let (left, retry) = roll_back(write, &intent, &progress.applied);
            if !retry {
                recovery::clear_intent(&intent.run_dir);
            }
            Err(Failure {
                kind,
                left,
                index_problem: None,
            })
        }
    }
}

/// How far a write got, which is what a rollback has to undo.
struct Progress {
    applied: Vec<Applied>,
    /// The index as it was before staging.
    index: IndexEntries,
    staging: bool,
}

struct Applied {
    /// Position in [`Write::files`].
    file: usize,
    /// Permissions of a deleted file.
    permissions: Option<fs::Permissions>,
    /// Where a trashed file went.
    trash: Option<PathBuf>,
}

fn proceed(
    write: &Write<'_>,
    intent: &PersistedIntent,
    base_head: Option<&str>,
    progress: &mut Progress,
    post_write: impl FnOnce() -> Result<Vec<PathBuf>, String>,
    verify: impl FnOnce() -> Result<(), String>,
) -> Result<String, FailureKind> {
    let Write {
        vault,
        child_env,
        message,
        files,
        ..
    } = *write;
    change_files(write, intent, progress)?;
    let extra_paths = post_write().map_err(FailureKind::PostWrite)?;
    verify().map_err(FailureKind::Verify)?;
    check_exact(write)?;

    let (mut plain, mut forced) = (extra_paths.clone(), Vec::new());
    for file in files {
        // Git knows nothing about a deleted file it never tracked.
        if file.after == After::Absent && !progress.index.has(&file.path) {
            continue;
        }
        let group = if file.force_add {
            &mut forced
        } else {
            &mut plain
        };
        group.push(PathBuf::from(&file.path));
    }
    let mut paths = [plain.as_slice(), forced.as_slice()].concat();
    paths.sort();
    paths.dedup();

    let extra_index = IndexEntries::read(vault, child_env, &extra_paths)
        .map_err(FailureKind::Commit)?;
    progress.index.extend(extra_index);
    progress.staging = true;
    let committed = ob::stage_paths(vault, child_env, &plain, false)
        .and_then(|()| ob::stage_paths(vault, child_env, &forced, true));
    #[cfg(test)]
    reach(FaultPoint::Indexed)?;
    let committed = committed.and_then(|()| {
        ob::commit_staged_paths(vault, child_env, message, &paths)
    });
    let sha = match committed {
        Ok(Some(sha)) => sha,
        Ok(None) => return Err(FailureKind::NothingCommitted),
        Err(error) => committed_despite_error(
            vault,
            child_env,
            base_head,
            subject_of(message),
        )
        .map(|(sha, _)| sha)
        .ok_or(FailureKind::Commit(error))?,
    };
    #[cfg(test)]
    reach(FaultPoint::Committed)?;
    Ok(sha)
}

fn change_files(
    write: &Write<'_>,
    intent: &PersistedIntent,
    progress: &mut Progress,
) -> Result<(), FailureKind> {
    for index in 0..write.files.len() {
        #[cfg(test)]
        reach(FaultPoint::BeforeWrite(index))?;
        let applied = apply(write, intent, index)?;
        progress.applied.push(applied);
        die_after(index + 1);
    }
    #[cfg(test)]
    reach(FaultPoint::BeforeWrite(write.files.len()))?;
    Ok(())
}

/// Debug builds end here, as a killed process would, once
/// `BOB_VAULT_REWRITE_TEST_DIE_AFTER` files are written. Tests of whole
/// commands use it. Release builds compile it out.
fn die_after(written: usize) {
    #[cfg(debug_assertions)]
    if crate::native::env::var("BOB_VAULT_REWRITE_TEST_DIE_AFTER")
        .is_ok_and(|count| count == written.to_string())
    {
        std::process::exit(70);
    }
    #[cfg(not(debug_assertions))]
    let _ = written;
}

/// Refuse to commit a file that somebody changed right after it was written.
fn check_exact(write: &Write<'_>) -> Result<(), FailureKind> {
    if !write.exact {
        return Ok(());
    }
    for file in write.files {
        refuse_links(write.vault, &file.path).map_err(FailureKind::Unsafe)?;
        if !holds(&write.vault.join(&file.path), file.after_bytes()) {
            return Err(FailureKind::Stale(file.path.clone()));
        }
    }
    Ok(())
}

/// Change one file, unless it no longer matches its before-image.
fn apply(
    write: &Write<'_>,
    intent: &PersistedIntent,
    index: usize,
) -> Result<Applied, FailureKind> {
    let file = &write.files[index];
    let absolute = write.vault.join(&file.path);
    let temporary = temporary_path(&absolute, &intent.run_id, index);
    let ready = || {
        if write.exact {
            refuse_links(write.vault, &file.path)
                .map_err(FailureKind::Unsafe)?;
        }
        if holds(&absolute, file.before.as_deref()) {
            Ok(())
        } else {
            Err(FailureKind::Stale(file.path.clone()))
        }
    };
    let failed = |detail: String| {
        FailureKind::Write(format!("could not write {}: {detail}", file.path))
    };
    ready()?;
    let mut applied = Applied {
        file: index,
        permissions: None,
        trash: None,
    };
    match &file.after {
        After::Bytes(bytes) if file.before.is_some() => {
            // The before-image is compared again once the new bytes are on
            // disk, so only the rename is left between the check and the
            // change.
            replace(&absolute, &temporary, bytes, || {
                #[cfg(test)]
                reach(FaultPoint::Staged(index))?;
                ready()
            })
            .map_err(|error| match error {
                ReplaceError::NotReady(kind) => kind,
                ReplaceError::Failed(detail) => failed(detail),
            })?;
        }
        After::Bytes(bytes) => {
            install_create(&absolute, &temporary, bytes).map_err(|error| {
                match error {
                    CreateError::Appeared => {
                        FailureKind::Stale(file.path.clone())
                    }
                    CreateError::Failed(detail) => failed(detail),
                }
            })?;
        }
        After::Absent => {
            applied.permissions = fs::metadata(&absolute)
                .ok()
                .map(|metadata| metadata.permissions());
            fs::remove_file(&absolute).map_err(|error| {
                FailureKind::Write(format!(
                    "could not delete {}: {error}",
                    file.path
                ))
            })?;
        }
        After::Trash => {
            applied.trash =
                Some(trash(write.vault, &absolute, &file.path, index, intent)?);
        }
    }
    if let Some(parent) = absolute.parent() {
        recovery::sync_dir(parent);
    }
    Ok(applied)
}

/// Move one file into the vault trash, using the intent's pre-assigned
/// destination. On an install-time collision (a file appeared at the
/// destination after the intent was persisted), the next free Obsidian
/// suffix wins and the intent records the actual destination.
fn trash(
    vault: &Path,
    absolute: &Path,
    relative: &str,
    index: usize,
    intent: &PersistedIntent,
) -> Result<PathBuf, FailureKind> {
    let failed = |detail: String| {
        FailureKind::Write(format!("could not trash {relative}: {detail}"))
    };
    let mut destination = intent.files[index]
        .trash_destination
        .as_deref()
        .map(|destination| vault.join(destination))
        .ok_or_else(|| failed("it has no trash destination".to_string()))?;
    if destination.exists() {
        let file_name = absolute
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("note.md");
        let (fresh, fresh_relative) =
            recovery::pick_trash_destination(vault, file_name)
                .map_err(|failure| failed(failure.message))?;
        recovery::record_trash_destination(
            &intent.run_dir,
            index,
            &fresh_relative,
        )
        .map_err(|failure| failed(failure.message))?;
        destination = fresh;
    }
    fs::rename(absolute, &destination)
        .map_err(|error| failed(error.to_string()))?;
    Ok(destination)
}

/// Put back every applied file that still holds what was written. Returns
/// what was left, and whether a retry could still put something back.
fn roll_back(
    write: &Write<'_>,
    intent: &PersistedIntent,
    applied: &[Applied],
) -> (Vec<String>, bool) {
    let mut left = Vec::new();
    let mut retry = false;
    for applied in applied {
        let file = &write.files[applied.file];
        let absolute = write.vault.join(&file.path);
        match put_back(write, intent, applied, file, &absolute) {
            Ok(()) => {}
            Err(PutBackError::Changed(what)) => left.push(what),
            Err(PutBackError::Failed(error)) => {
                left.push(format!(
                    "could not restore {}: {error}",
                    absolute.display()
                ));
                retry = true;
            }
        }
    }
    (left, retry)
}

enum PutBackError {
    /// Someone changed the file since; it stays as it is.
    Changed(String),
    Failed(String),
}

fn put_back(
    write: &Write<'_>,
    intent: &PersistedIntent,
    applied: &Applied,
    file: &FileWrite,
    absolute: &Path,
) -> Result<(), PutBackError> {
    let changed = || PutBackError::Changed(absolute.display().to_string());
    if write.exact && refuse_links(write.vault, &file.path).is_err() {
        return Err(changed());
    }
    let temporary = temporary_path(absolute, &intent.run_id, applied.file);
    match (&file.after, &file.before) {
        (After::Bytes(bytes), before) => {
            if !holds(absolute, Some(bytes)) {
                return Err(changed());
            }
            match before {
                Some(before) => restore(absolute, &temporary, before),
                None => {
                    fs::remove_file(absolute).map_err(|error| error.to_string())
                }
            }
            .map_err(PutBackError::Failed)
        }
        (After::Absent, Some(before)) => put_deleted_back(
            absolute,
            &temporary,
            before,
            applied.permissions.clone(),
        )
        .map_err(|error| match error {
            CreateError::Appeared => changed(),
            CreateError::Failed(detail) => PutBackError::Failed(detail),
        }),
        (After::Trash, Some(before)) => {
            let Some(destination) = applied.trash.as_deref() else {
                return Ok(());
            };
            // The original is back already: leave the trash copy for
            // Obsidian to show.
            if absolute.exists() {
                return Ok(());
            }
            if !holds(destination, Some(before)) {
                return Err(PutBackError::Changed(format!(
                    "could not restore {}: the trash copy changed",
                    absolute.display()
                )));
            }
            fs::rename(destination, absolute)
                .map_err(|error| PutBackError::Failed(error.to_string()))
        }
        (After::Absent | After::Trash, None) => Ok(()),
    }
}

/// Where a file's new bytes wait before they are installed. The name follows
/// from the intent, so recovery can remove what a crash left behind, and the
/// dot keeps Obsidian from indexing it.
pub(super) fn temporary_path(
    absolute: &Path,
    run_id: &str,
    index: usize,
) -> PathBuf {
    absolute.with_file_name(format!(".bob-{run_id}-{index}.tmp"))
}

#[derive(Debug)]
enum ReplaceError {
    NotReady(FailureKind),
    Failed(String),
}

/// Replace a file in one step, keeping its permissions, if `ready` still
/// agrees once the new bytes are on disk.
fn replace(
    absolute: &Path,
    temporary: &Path,
    contents: &[u8],
    ready: impl FnOnce() -> Result<(), FailureKind>,
) -> Result<(), ReplaceError> {
    let result = (|| {
        let permissions = fs::metadata(absolute)
            .map(|metadata| metadata.permissions())
            .ok();
        stage(temporary, contents, permissions)
            .map_err(ReplaceError::Failed)?;
        ready().map_err(ReplaceError::NotReady)?;
        fs::rename(temporary, absolute).map_err(|error| {
            ReplaceError::Failed(format!(
                "could not install {}: {error}",
                absolute.display()
            ))
        })
    })();
    #[cfg(test)]
    if matches!(result, Err(ReplaceError::NotReady(FailureKind::Crash))) {
        return result;
    }
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

/// Put a rewritten file's earlier bytes back in one step.
pub(super) fn restore(
    absolute: &Path,
    temporary: &Path,
    before: &[u8],
) -> Result<(), String> {
    replace(absolute, temporary, before, || Ok(())).map_err(|error| match error
    {
        ReplaceError::Failed(detail) => detail,
        ReplaceError::NotReady(kind) => format!("{kind:?}"),
    })
}

/// Put a deleted file back with its permissions, unless the path is taken.
pub(super) fn put_deleted_back(
    absolute: &Path,
    temporary: &Path,
    before: &[u8],
    permissions: Option<fs::Permissions>,
) -> Result<(), CreateError> {
    install_create(absolute, temporary, before)?;
    if let Some(permissions) = permissions {
        fs::set_permissions(absolute, permissions).map_err(|error| {
            CreateError::Failed(format!(
                "could not restore the permissions of {}: {error}",
                absolute.display()
            ))
        })?;
    }
    Ok(())
}

fn stage(
    temporary: &Path,
    contents: &[u8],
    permissions: Option<fs::Permissions>,
) -> Result<(), String> {
    let _ = fs::remove_file(temporary);
    recovery::write_synced(temporary, contents)
        .and_then(|()| match permissions {
            Some(permissions) => fs::set_permissions(temporary, permissions),
            None => Ok(()),
        })
        .map_err(|error| {
            let _ = fs::remove_file(temporary);
            format!("could not stage {}: {error}", temporary.display())
        })
}

#[derive(Debug)]
pub(super) enum CreateError {
    /// The target appeared after planning: refuse, never overwrite.
    Appeared,
    Failed(String),
}

/// Install a create without replacing a path that appeared after the
/// stale check. Prefer `hard_link(temp, target)` then unlink the temp
/// (the link fails when the target exists); when hard links are
/// unsupported, fall back to `create_new`. Mirrors
/// `capture::commit::install_new_file`.
fn install_create(
    absolute: &Path,
    temporary: &Path,
    contents: &[u8],
) -> Result<(), CreateError> {
    if let Some(parent) = absolute.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| {
            CreateError::Failed(format!(
                "could not create {}: {error}",
                parent.display()
            ))
        })?;
    }
    stage(temporary, contents, None).map_err(CreateError::Failed)?;
    let link = || {
        #[cfg(test)]
        if FORCE_CREATE_NEW.with(std::cell::Cell::get) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        fs::hard_link(temporary, absolute)
    };
    let result = match link() {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(CreateError::Appeared)
        }
        Err(error) if hard_link_unsupported(&error) => {
            install_create_new(absolute, contents)
        }
        Err(error) => Err(CreateError::Failed(format!(
            "could not install {}: {error}",
            absolute.display()
        ))),
    };
    let _ = fs::remove_file(temporary);
    result
}

fn install_create_new(
    absolute: &Path,
    contents: &[u8],
) -> Result<(), CreateError> {
    use io::Write as _;

    let failed = |error: io::Error| {
        CreateError::Failed(format!(
            "could not install {}: {error}",
            absolute.display()
        ))
    };
    let mut file = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(absolute)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(CreateError::Appeared);
        }
        Err(error) => return Err(failed(error)),
    };
    file.write_all(contents)
        .and_then(|()| file.sync_all())
        .map_err(|error| {
            let _ = fs::remove_file(absolute);
            failed(error)
        })
}

fn hard_link_unsupported(error: &io::Error) -> bool {
    use io::ErrorKind;
    match error.kind() {
        ErrorKind::Unsupported
        | ErrorKind::PermissionDenied
        | ErrorKind::CrossesDevices => true,
        _ => matches!(
            error.raw_os_error(),
            Some(code)
                if code == libc::EPERM
                    || code == libc::EXDEV
                    || code == libc::ENOTSUP
        ),
    }
}

/// The index entries of some paths, kept so a write that stages them and then
/// fails can leave the index as it found it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct IndexEntries {
    paths: Vec<String>,
    /// `<mode> <object> <stage>\t<path>`, as `git ls-files --stage` prints it.
    entries: Vec<String>,
}

impl IndexEntries {
    fn read(
        vault: &Path,
        child_env: &ob::ChildEnv,
        paths: &[PathBuf],
    ) -> Result<Self, String> {
        // Without a path, Git would list the whole vault.
        if paths.is_empty() {
            return Ok(Self::default());
        }
        let output = ob::git_command_literal(vault, child_env)
            .args(["ls-files", "--stage", "-z", "--"])
            .args(paths)
            .output()
            .map_err(|error| format!("failed to run git ls-files: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "git ls-files failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(Self {
            paths: paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
            entries: String::from_utf8_lossy(&output.stdout)
                .split_terminator('\0')
                .map(str::to_string)
                .collect(),
        })
    }

    fn extend(&mut self, other: Self) {
        self.paths.extend(other.paths);
        self.entries.extend(other.entries);
    }

    fn has(&self, path: &str) -> bool {
        self.entries.iter().any(|entry| {
            entry.split_once('\t').is_some_and(|(_, name)| name == path)
        })
    }

    pub(super) fn restore(
        &self,
        vault: &Path,
        child_env: &ob::ChildEnv,
    ) -> Result<(), String> {
        use io::Write as _;

        if self.paths.is_empty() {
            return Ok(());
        }
        // Mode 0 drops whatever the write staged at a path.
        let no_object = "0".repeat(object_id_length(vault, child_env)?);
        let mut input = String::new();
        for path in &self.paths {
            input.push_str(&format!("0 {no_object}\t{path}\0"));
        }
        for entry in &self.entries {
            input.push_str(entry);
            input.push('\0');
        }
        let mut child = ob::git_command(vault, child_env)
            .args(["update-index", "-z", "--index-info"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                format!("failed to run git update-index: {error}")
            })?;
        // Git closing the pipe early shows up in its exit status below.
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
        let output = child.wait_with_output().map_err(|error| {
            format!("failed to wait for git update-index: {error}")
        })?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        }
    }
}

fn object_id_length(
    vault: &Path,
    child_env: &ob::ChildEnv,
) -> Result<usize, String> {
    let output = ob::git_command(vault, child_env)
        .args(["rev-parse", "--show-object-format"])
        .output()
        .map_err(|error| format!("failed to run git rev-parse: {error}"))?;
    match String::from_utf8_lossy(&output.stdout).trim() {
        "sha1" => Ok(40),
        "sha256" => Ok(64),
        other => Err(format!("unknown Git object format '{other}'")),
    }
}

/// Where a test can interrupt a write. The numbers are positions in
/// [`Write::files`]; `BeforeWrite(files.len())` is after the last one.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FaultPoint {
    BeforeWrite(usize),
    /// The new bytes are on disk next to the file, which is still unchanged.
    Staged(usize),
    /// Everything is in the index and nothing is committed.
    Indexed,
    /// Committed, but the intent does not say so yet.
    Committed,
    /// The intent names the commit but is still there.
    Recorded,
}

#[cfg(test)]
enum Fault {
    /// Stop as a killed process would, with no cleanup.
    Crash,
    /// Someone else does this at that moment.
    Meanwhile(Box<dyn Fn()>),
}

#[cfg(test)]
thread_local! {
    static FAULT: std::cell::RefCell<Option<(FaultPoint, Fault)>> =
        const { std::cell::RefCell::new(None) };
    static FORCE_CREATE_NEW: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

/// Crash every write at `point` until this is called with `None`.
#[cfg(test)]
pub(crate) fn set_crash_at(point: Option<FaultPoint>) {
    FAULT.with_borrow_mut(|fault| {
        *fault = point.map(|point| (point, Fault::Crash));
    });
}

/// Run `action` whenever a write reaches `point`, until `set_crash_at(None)`.
#[cfg(test)]
pub(crate) fn set_meanwhile(point: FaultPoint, action: impl Fn() + 'static) {
    FAULT.with_borrow_mut(|fault| {
        *fault = Some((point, Fault::Meanwhile(Box::new(action))));
    });
}

/// Force the `create_new` fallback for creates (test-only).
#[cfg(test)]
pub(super) fn set_force_create_new(force: bool) {
    FORCE_CREATE_NEW.with(|slot| slot.set(force));
}

#[cfg(test)]
fn reach(point: FaultPoint) -> Result<(), FailureKind> {
    FAULT.with_borrow(|fault| match fault {
        Some((at, Fault::Crash)) if *at == point => Err(FailureKind::Crash),
        Some((at, Fault::Meanwhile(action))) if *at == point => {
            action();
            Ok(())
        }
        _ => Ok(()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_never_replaces_a_file_that_appeared() {
        let temp = tempfile::tempdir().expect("scratch dir");
        let target = temp.path().join("sub/new.md");
        let install = |target: &Path, contents: &str| {
            install_create(
                target,
                &temporary_path(target, "run", 0),
                contents.as_bytes(),
            )
        };
        install(&target, "hello\n").expect("first install wins");
        assert_eq!(fs::read_to_string(&target).expect("created"), "hello\n");
        let raced = install(&target, "other\n");
        assert!(
            matches!(raced, Err(CreateError::Appeared)),
            "a file that appeared after planning refuses: {raced:?}"
        );
        assert_eq!(
            fs::read_to_string(&target).expect("kept"),
            "hello\n",
            "the raced file is never overwritten"
        );
        set_force_create_new(true);
        let fallback = temp.path().join("sub/fallback.md");
        install(&fallback, "fallback\n").expect("create_new installs");
        assert_eq!(
            fs::read_to_string(&fallback).expect("fallback"),
            "fallback\n"
        );
        let fallback_raced = install(&fallback, "other\n");
        assert!(
            matches!(fallback_raced, Err(CreateError::Appeared)),
            "the fallback also refuses: {fallback_raced:?}"
        );
        set_force_create_new(false);
        assert_eq!(
            fs::read_dir(temp.path().join("sub")).unwrap().count(),
            2,
            "no temporary file is left"
        );
    }
}
