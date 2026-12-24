//! One shared vault-rewrite transaction for global renames.
//!
//! Extracted from `bob types rename` (`src/native/pomodoro_themes/rename.rs`)
//! so every vocabulary rename — themes today, relation labels next — runs the
//! same steps: online vault identity check (`vault_mismatch`), bounded
//! lock wait (`lock_busy`), the worktree check
//! (`not_a_worktree`), pre-sync unless offline (`sync_failed`), planning
//! through a caller closure over the synced files, before-image snapshots and
//! the stale check (`stale_note`), dirty-path rules (offline refuses with
//! `dirty_paths`; online notes pre-sync inclusion), a durable intent
//! journal with crash recovery (`recovery_pending`), atomic writes with
//! rollback, trash removes that move the file into `.trash/`, no-replace
//! creates that never overwrite a file that appeared after planning, a
//! post-write hook for the journal append, a verify hook that restores on
//! failure (`verify_failed`), one commit with the caller's subject,
//! unstaging on failure, and committed-despite-error handling, then
//! post-sync, with "sync pending" reported separately.
//!
//! The write itself, from the intent to the commit, is `guarded`. Callers
//! that already hold `bob_sync.lock` reach it through [`commit_locked`],
//! which takes bytes and neither locks nor syncs, or through
//! [`write_locked`], which does not commit either.
//!
//! The caller owns everything domain-specific: planning and validation,
//! the journal event, verification, the success report, and all output. The
//! failure codes and message shapes below are the `bob types rename`
//! contract, kept so that move stays byte-for-byte.

mod guarded;
mod locked;
mod recovery;

#[cfg(test)]
pub(crate) use guarded::{set_crash_at, FaultPoint};
pub(crate) use locked::{check_path, commit_locked, write_locked, FileChange};
pub(crate) use recovery::{has_pending, recover_pending};

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use guarded::{After, FailureKind, FileWrite};

use crate::native::{
    ob::{self, LockWaitError},
    periods,
    style::Styler,
    vault_sync,
};

/// Bounded wait for `bob_sync.lock` before any vault rewrite.
const LOCK_WAIT: Duration = Duration::from_secs(3);

/// One transaction failure: a stable machine-readable code, the human
/// message, and an optional retry hint. Codes are the rename contract
/// (`vault_mismatch`, `lock_busy`, `not_a_worktree`, `sync_failed`, `stale_note`,
/// `dirty_paths`, `verify_failed`, plus `recovery_pending` for an
/// interrupted rewrite recovery could not roll back, plus `io` for the Git
/// status read, plus `agent_request_refused` when an agent's rewrite would
/// make a change that is Bryan's alone). [`commit_locked`] adds `unsafe_path`
/// and `git_busy`.
/// `kind` is an additive machine-readable failure kind (`"network"` when
/// the vault remote was unreachable); `None` preserves the old untyped
/// shape.
#[derive(Debug, Clone)]
pub(crate) struct TxnFailure {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) hint: Option<String>,
    pub(crate) kind: Option<&'static str>,
}

impl TxnFailure {
    pub(crate) fn new(
        code: &'static str,
        message: impl Into<String>,
        hint: Option<impl Into<String>>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            hint: hint.map(Into::into),
            kind: None,
        }
    }

    /// Attach a machine-readable kind (for example `"network"`).
    pub(crate) fn with_kind(mut self, kind: &'static str) -> Self {
        self.kind = Some(kind);
        self
    }
}

/// One planned file rewrite, create, or trash: vault-relative `/`-joined
/// path plus the exact before-image the planner saw and the after-image to
/// write. `before_contents` is `Some` for a rewrite or trash (the stale
/// check compares the live file against it) and `None` for a create (the
/// stale check requires the target to still be absent). `trash` moves the
/// file into the vault's `.trash/` instead of writing it; `after_contents`
/// is ignored for trash entries (use `FileRewrite::trash`).
#[derive(Debug, Clone)]
pub(crate) struct FileRewrite {
    pub(crate) path: String,
    pub(crate) before_contents: Option<String>,
    pub(crate) after_contents: String,
    pub(crate) trash: bool,
}

/// The caller plan a transaction runs: the file rewrites, the single commit
/// subject, the post-write hook (journal append; its `Ok` paths join the
/// commit, its `Err` message becomes the `verify_failed` detail), the
/// verify hook (rescan; its `Err` detail becomes the `verify_failed`
/// detail), the post-commit hook (cache invalidation), and opaque caller
/// context (report inputs) returned untouched in the outcome.
pub(crate) struct ReadyPlan<C> {
    pub(crate) files: Vec<FileRewrite>,
    pub(crate) subject: String,
    pub(crate) post_write: Box<dyn FnOnce() -> Result<Vec<PathBuf>, String>>,
    pub(crate) verify: Box<dyn FnOnce() -> Result<(), String>>,
    pub(crate) on_committed: Box<dyn FnOnce()>,
    pub(crate) context: C,
}

/// A committed transaction: the new SHA and subject, the pre/post sync
/// states (`"ok"` or `"skipped"`, post also `"failed"`), the optional
/// dirty-inclusion warning, the optional post-sync-failure warning, the
/// optional warning from recovering an interrupted rewrite at the start of
/// the run, and the caller's untouched context.
#[derive(Debug)]
pub(crate) struct TxnOutcome<C> {
    pub(crate) sha: String,
    pub(crate) subject: String,
    pub(crate) sync_pre: &'static str,
    pub(crate) sync_post: &'static str,
    pub(crate) post_sync_warning: Option<String>,
    pub(crate) dirty_warning: Option<String>,
    pub(crate) recovery_warning: Option<String>,
    pub(crate) context: C,
}

/// Recover an interrupted transaction before a caller builds its initial
/// write preview. Conversion commands must do this first because a partial
/// prior write can make their planner refuse before `run` gets a chance to
/// recover under its own lock.
pub(crate) fn recover_before_planning(
    vault: &Path,
    child_env: &ob::ChildEnv,
    command_name: &'static str,
    offline: bool,
    json_mode: bool,
) -> Result<Option<String>, TxnFailure> {
    if !offline && let Some(detail) = vault_sync::vault_identity_problem(vault)
    {
        return Err(TxnFailure::new(
            "vault_mismatch",
            detail,
            Some("point BOB_DIR at the vault passed with -b, or use --offline"),
        ));
    }
    let _lock = {
        let on_first_wait = move || {
            if json_mode {
                eprintln!("waiting for another vault maintenance run…");
            } else {
                eprintln!(
                    "  {}",
                    Styler::detect()
                        .dim("waiting for another vault maintenance run…")
                );
            }
        };
        match ob::acquire_lock_waiting(LOCK_WAIT, on_first_wait) {
            Ok(lock) => lock,
            Err(error) => {
                return Err(match error {
                    LockWaitError::Timeout { path } => TxnFailure::new(
                        "lock_busy",
                        format!(
                            "another Bob vault maintenance run is already active (waited on {})",
                            path.display()
                        ),
                        Some("wait for the other maintenance run to finish, then retry"),
                    ),
                    other => TxnFailure::new(
                        "lock_busy",
                        format!("could not acquire the vault maintenance lock: {other}"),
                        Some("wait for the other maintenance run to finish, then retry"),
                    ),
                });
            }
        }
    };
    let warning = recovery::recover_pending(vault, child_env)?;
    if let Some(message) = warning.as_deref() {
        eprintln!("{command_name}: {message}");
    }
    Ok(warning)
}

/// Run one vault-rewrite transaction: lock, interrupted-rewrite recovery,
/// worktree check, pre-sync, plan, snapshot and stale check, dirty rules,
/// intent journal, atomic writes, post-write hook, verify hook, one commit,
/// post-commit hook, and post-sync. A crash between the journal persist and
/// the intent removal leaves the intent for the next run (or the vault-sync
/// pre-cycle) to roll back or refuse with `recovery_pending`.
pub(crate) fn run<C>(
    vault: &Path,
    child_env: &ob::ChildEnv,
    command_name: &'static str,
    worktree_subject: &str,
    offline: bool,
    json_mode: bool,
    plan: impl FnOnce() -> Result<ReadyPlan<C>, TxnFailure>,
) -> Result<TxnOutcome<C>, TxnFailure> {
    if !offline && let Some(detail) = vault_sync::vault_identity_problem(vault)
    {
        return Err(TxnFailure::new(
            "vault_mismatch",
            detail,
            Some("point BOB_DIR at the vault passed with -b, or use --offline"),
        ));
    }
    // Take bob_sync.lock first (wait at most 3s like the other writers).
    let _lock = {
        let on_first_wait = move || {
            if json_mode {
                eprintln!("waiting for another vault maintenance run…");
            } else {
                eprintln!(
                    "  {}",
                    Styler::detect()
                        .dim("waiting for another vault maintenance run…")
                );
            }
        };
        match ob::acquire_lock_waiting(LOCK_WAIT, on_first_wait) {
            Ok(lock) => lock,
            Err(error) => {
                return Err(match error {
                    LockWaitError::Timeout { path } => TxnFailure::new(
                        "lock_busy",
                        format!(
                            "another Bob vault maintenance run is already active (waited on {})",
                            path.display()
                        ),
                        Some("wait for the other maintenance run to finish, then retry"),
                    ),
                    other => TxnFailure::new(
                        "lock_busy",
                        format!("could not acquire the vault maintenance lock: {other}"),
                        Some("wait for the other maintenance run to finish, then retry"),
                    ),
                });
            }
        }
    };

    // Recover an interrupted rewrite under the lock before touching the
    // vault: a rolled-back intent reports one warning, an unrecoverable
    // one refuses before any new write.
    let recovery_warning = match recovery::recover_pending(vault, child_env) {
        Ok(warning) => {
            if let Some(notice) = warning.as_deref() {
                eprintln!("{command_name}: {notice}");
            }
            warning
        }
        Err(failure) => return Err(failure),
    };

    match ob::detect_git_worktree(vault, child_env) {
        Ok(true) => {}
        Ok(false) | Err(_) => {
            return Err(TxnFailure::new(
                "not_a_worktree",
                format!(
                    "{worktree_subject} require a Git worktree: {}",
                    vault.display()
                ),
                Some("initialize or open the Bob vault as a Git worktree"),
            ));
        }
    }

    if !offline {
        let cycle =
            vault_sync::run_cycle_with_existing_lock_report(child_env, true);
        if !cycle.ok || !cycle.conflicts.is_empty() {
            let detail = if cycle.conflicts.is_empty() {
                cycle.error.unwrap_or_else(|| {
                    "vault sync reported failure".to_string()
                })
            } else {
                format!("vault sync conflict in {}", cycle.conflicts.join(", "))
            };
            return Err(TxnFailure::new(
                "sync_failed",
                format!("pre-sync failed: {detail}"),
                Some("re-run with --offline to commit locally without syncing"),
            ));
        }
    }

    let mut ready = plan()?;
    // Mechanical rewrites carry eligible Review and summary digests from the
    // original note so bob's own edits never read as Bryan's. Trash entries
    // move the file untouched, so they skip the digest carry.
    for file in &mut ready.files {
        if !file.trash
            && let Some(before) = file.before_contents.as_deref()
        {
            let subject = crate::native::intentions::fields::canonical_subject(
                &file.path,
            );
            file.after_contents = periods::note::carry_rewrite_digests(
                before,
                &file.after_contents,
                subject,
            )
            .map_err(|error| {
                TxnFailure::new(
                    error.code,
                    format!(
                        "could not carry draft digests in {}: {}",
                        file.path, error.message
                    ),
                    Some("repair the note's frontmatter, then re-run the rewrite"),
                )
            })?;
        }
    }
    let files = ready
        .files
        .into_iter()
        .map(FileWrite::from)
        .collect::<Vec<_>>();
    refuse_agent_requests(vault, &files)?;
    let touched_relative: BTreeSet<PathBuf> =
        files.iter().map(|file| PathBuf::from(&file.path)).collect();

    // Compare every target with the planner's before-image now, so a stale
    // plan refuses before the first write. Each one is compared again right
    // before its own write.
    let stale = |path: &str, rollback: &str| {
        TxnFailure::new(
            "stale_note",
            format!(
                "{path} changed since planning; retry the rename{rollback}"
            ),
            Some(format!(
                "re-run {command_name} to replan from the latest files"
            )),
        )
    };
    if let Some(path) = guarded::first_stale(vault, &files) {
        return Err(stale(path, ""));
    }

    // Dirty paths abort an offline rewrite; online they ride the pre-sync.
    let dirty = dirty_touched_paths(vault, &touched_relative)?;
    if offline && !dirty.is_empty() {
        return Err(TxnFailure::new(
            "dirty_paths",
            format!("rename paths are dirty: {}", dirty.join(", ")),
            Some("commit or restore those paths before an offline rename"),
        ));
    }
    let dirty_warning = if dirty.is_empty() {
        None
    } else {
        Some(format!(
            "dirty paths will be included by the pre-sync: {}",
            dirty.join(", ")
        ))
    };

    // Snapshot the relation-label journal before the post-write hook so a
    // rename event never survives a rolled-back transaction, including when
    // the host journal did not exist before the append.
    let journal_before = snapshot_journal(vault);
    let committed = guarded::write_and_commit(
        &guarded::Write {
            vault,
            child_env,
            message: &ready.subject,
            files: &files,
            exact: false,
        },
        ready.post_write,
        ready.verify,
    )
    .map_err(|failure| {
        let rollback = guarded::rollback_note(&failure.left);
        let index = failure
            .index_problem
            .map(|problem| {
                format!("; could not unstage rename paths: {problem}")
            })
            .unwrap_or_default();
        let rolled_back = |message: String| {
            TxnFailure::new(
                "verify_failed",
                message,
                Some("the rename was rolled back; inspect the listed paths and retry"),
            )
        };
        let check_git = |message: String| {
            TxnFailure::new(
                "verify_failed",
                message,
                Some("check the vault Git state and retry"),
            )
        };
        match failure.kind {
            FailureKind::Refused(failure) => failure,
            FailureKind::Stale(path) => stale(&path, &rollback),
            FailureKind::Unsafe(message) | FailureKind::Write(message) => {
                rolled_back(format!("{message}{rollback}"))
            }
            FailureKind::PostWrite(message) => {
                restore_journal(vault, &journal_before);
                rolled_back(message)
            }
            FailureKind::Verify(message) => {
                restore_journal(vault, &journal_before);
                rolled_back(format!(
                    "could not apply and verify the rename: {message}"
                ))
            }
            FailureKind::NothingCommitted => {
                restore_journal(vault, &journal_before);
                check_git(format!(
                    "rename verified but produced no scoped Git commit{index}"
                ))
            }
            FailureKind::Commit(error) => {
                restore_journal(vault, &journal_before);
                check_git(format!("Git commit failed: {error}{index}"))
            }
            #[cfg(test)]
            FailureKind::Crash => crash_injected(),
        }
    })?;
    if let Some(warning) = &committed.record_warning {
        eprintln!("{command_name}: warning: {warning}");
    }

    (ready.on_committed)();

    let sync_pre = if offline { "skipped" } else { "ok" };
    let (sync_post, post_sync_warning) = if offline {
        ("skipped", None)
    } else {
        let cycle =
            vault_sync::run_cycle_with_existing_lock_report(child_env, true);
        if !cycle.ok || !cycle.conflicts.is_empty() {
            let detail = if cycle.conflicts.is_empty() {
                cycle.error.unwrap_or_else(|| {
                    "vault sync reported failure".to_string()
                })
            } else {
                format!("vault sync conflict in {}", cycle.conflicts.join(", "))
            };
            (
                "failed",
                Some(format!(
                    "the rename is committed locally; post-sync failed ({detail}); run bob vault-sync"
                )),
            )
        } else {
            ("ok", None)
        }
    };
    Ok(TxnOutcome {
        sha: committed.sha,
        subject: ready.subject,
        sync_pre,
        sync_post,
        post_sync_warning,
        dirty_warning,
        recovery_warning,
        context: ready.context,
    })
}

impl From<FileRewrite> for FileWrite {
    fn from(file: FileRewrite) -> Self {
        Self {
            path: file.path,
            before: file.before_contents.map(String::into_bytes),
            after: if file.trash {
                After::Trash
            } else {
                After::Bytes(file.after_contents.into_bytes())
            },
            force_add: false,
        }
    }
}

/// What a test sees when it stops a write mid-way: no cleanup ran, exactly as
/// in a killed process.
#[cfg(test)]
fn crash_injected() -> TxnFailure {
    TxnFailure::new("crash_injected", "injected crash", None::<String>)
}

/// Agents cannot request agents: refuse, before any snapshot, intent, or
/// write, a rewrite whose Markdown files add an `#agent` family tag, alter a
/// task-owned `sase` block, or touch `agent_instructions` while
/// `agent.name_env` names an agent. A delete or trash entry writes nothing, so
/// it counts as removing its file; a rename that only moves a tagged task, a
/// block, or a whole note adds nothing.
fn refuse_agent_requests(
    vault: &Path,
    files: &[FileWrite],
) -> Result<(), TxnFailure> {
    use crate::native::agent_tags;
    let settings = crate::native::task_status_hooks::read_tasks_settings(vault);
    let texts = files
        .iter()
        .filter(|file| agent_tags::is_markdown_path(Path::new(&file.path)))
        .map(|file| {
            let after = match &file.after {
                After::Bytes(bytes) => bytes.as_slice(),
                After::Absent | After::Trash => b"",
            };
            (
                String::from_utf8_lossy(file.before.as_deref().unwrap_or(b"")),
                String::from_utf8_lossy(after),
            )
        })
        .collect::<Vec<(Cow<'_, str>, Cow<'_, str>)>>();
    agent_tags::refuse_added_for_agent_with_settings(
        texts
            .iter()
            .map(|(before, after)| (before.as_ref(), after.as_ref())),
        &settings,
    )
    .map_err(|message| {
        TxnFailure::new(
            agent_tags::AGENT_REQUEST_REFUSED,
            message,
            None::<String>,
        )
    })
}

fn snapshot_journal(vault: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut map = BTreeMap::new();
    let dir = vault.join(".bob/relations");
    let Ok(entries) = fs::read_dir(&dir) else {
        return map;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
            continue;
        }
        map.insert(path.clone(), fs::read(&path).ok());
    }
    map
}

fn restore_journal(vault: &Path, before: &BTreeMap<PathBuf, Option<Vec<u8>>>) {
    // Only touch files we snapshotted plus any new journal file created
    // by the post-write hook. A concurrent external edit that no longer
    // matches the post-write bytes is left in place.
    let dir = vault.join(".bob/relations");
    let mut candidates: BTreeSet<PathBuf> = before.keys().cloned().collect();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") {
                candidates.insert(path);
            }
        }
    }
    for absolute in candidates {
        let current = fs::read(&absolute).ok();
        let wanted = before.get(&absolute).cloned().unwrap_or(None);
        // If the file did not exist before and still does not, nothing to do.
        // If it did not exist before and now exists, remove it only when it
        // contains exactly the post-write state (we cannot know the delta,
        // so remove any file that was absent before: the transaction owns
        // journal appends and no other writer appends under our lock).
        match (wanted, current) {
            (None, None) => {}
            (None, Some(_)) => {
                let _ = fs::remove_file(&absolute);
            }
            (Some(previous), _) => {
                let _ = fs::write(&absolute, previous);
            }
        }
    }
}

pub(crate) fn dirty_touched_paths(
    vault: &Path,
    touched: &BTreeSet<PathBuf>,
) -> Result<Vec<String>, TxnFailure> {
    if !vault.join(".git").exists() {
        return Ok(Vec::new());
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(vault)
        .arg("--literal-pathspecs")
        .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .output()
        .map_err(|error| {
            TxnFailure::new(
                "io",
                format!("could not inspect Git status: {error}"),
                Some("check Git availability and retry"),
            )
        })?;
    if !output.status.success() {
        return Err(TxnFailure::new(
            "io",
            "could not inspect Git status for the rename plan",
            Some("check that the Bob vault is a Git worktree and retry"),
        ));
    }
    let mut records = output.stdout.split(|byte| *byte == 0);
    let mut dirty = BTreeSet::new();
    while let Some(record) = records.next() {
        if record.len() < 4 {
            continue;
        }
        let status = String::from_utf8_lossy(&record[..2]);
        let path =
            PathBuf::from(String::from_utf8_lossy(&record[3..]).as_ref());
        dirty.insert(path);
        if (status.contains('R') || status.contains('C'))
            && let Some(previous) = records.next()
        {
            dirty.insert(PathBuf::from(
                String::from_utf8_lossy(previous).as_ref(),
            ));
        }
    }
    let touched = touched
        .iter()
        .map(|path| normalized_path(&vault_path(path)))
        .collect::<BTreeSet<_>>();
    let mut matches = dirty
        .into_iter()
        .filter(|path| touched.contains(&normalized_path(&vault_path(path))))
        .map(|path| vault_path(&path))
        .collect::<Vec<_>>();
    matches.sort();
    Ok(matches)
}

fn vault_path(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn normalized_path(path: &str) -> String {
    path.replace('\\', "/")
        .trim_start_matches("./")
        .to_ascii_lowercase()
}

pub(crate) fn git_head(
    vault: &Path,
    child_env: &ob::ChildEnv,
) -> Result<String, String> {
    let output = ob::git_command(vault, child_env)
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|error| format!("git rev-parse HEAD: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git rev-parse HEAD failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub(crate) fn unstage_paths(
    vault: &Path,
    child_env: &ob::ChildEnv,
    paths: &[PathBuf],
) -> String {
    let output = ob::git_command_literal(vault, child_env)
        .arg("reset")
        .arg("--quiet")
        .arg("HEAD")
        .arg("--")
        .args(paths)
        .output();
    match output {
        Ok(output) if output.status.success() => String::new(),
        Ok(output) => format!(
            "; could not unstage rename paths: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
        Err(error) => format!("; could not unstage rename paths: {error}"),
    }
}

pub(crate) fn committed_despite_error(
    vault: &Path,
    child_env: &ob::ChildEnv,
    old_head: Option<&str>,
    expected_subject: &str,
) -> Option<(String, String)> {
    let output = ob::git_command(vault, child_env)
        .args(["log", "-1", "--format=%H%n%s"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    let mut lines = text.lines();
    let sha = lines.next()?.to_string();
    let subject = lines.next().unwrap_or("").to_string();
    (old_head != Some(sha.as_str()) && subject == expected_subject)
        .then_some((sha, subject))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    use crate::native::env::TestEnvGuard;

    const COMMAND: &str = "bob types rename";
    const SUBJECT: &str = "theme renames";

    fn git(vault: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(vault)
            .args(args)
            .status()
            .expect("git runs");
        assert!(status.success(), "git {args:?} failed");
    }

    fn git_lines(vault: &Path, args: &[&str]) -> Vec<String> {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(vault)
            .args(args)
            .output()
            .expect("git runs");
        assert!(output.status.success(), "git {args:?} failed");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// A scratch Git vault with one committed note. Returns the temp dir
    /// (kept alive by the caller), the vault path, and a thread-local env
    /// guard pinning the maintenance lock to a vault-local file.
    fn scratch_vault(tag: &str) -> (tempfile::TempDir, PathBuf, TestEnvGuard) {
        let temp = tempfile::tempdir().expect("scratch dir");
        let vault = temp.path().join("vault");
        fs::create_dir_all(&vault).expect("vault dir");
        git(&vault, &["init", "-q"]);
        git(&vault, &["config", "user.email", "t@t"]);
        git(&vault, &["config", "user.name", "t"]);
        fs::write(vault.join("note.md"), "hello\n").expect("seed note");
        git(&vault, &["add", "-A"]);
        git(&vault, &["commit", "-qm", "init"]);
        let lock = temp.path().join(format!("{tag}.lock"));
        // Isolate the intent journal too: every transaction persists one,
        // and tests must never touch the real `~/.local/state`.
        let state = temp.path().join(format!("{tag}.state"));
        fs::create_dir_all(&state).expect("state dir");
        let guard = TestEnvGuard::set(&[
            ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock.as_os_str())),
            ("XDG_STATE_HOME", Some(state.as_os_str())),
        ]);
        (temp, vault, guard)
    }

    /// Extra BOB_DIR + sync-state overrides for the online (syncing) tests.
    /// The state file lives beside the vault so the pre-sync cycle never
    /// stages it into the vault itself.
    fn sync_env(vault: &Path) -> TestEnvGuard {
        let state = vault.parent().unwrap_or(vault).join("sync-state.json");
        TestEnvGuard::set(&[
            ("BOB_DIR", Some(vault.as_os_str())),
            ("BOB_VAULT_SYNC_STATE_FILE", Some(state.as_os_str())),
            (
                "BOB_CONFIG_FILE",
                Some(OsStr::new("/nonexistent-bob-cli-test-config.yml")),
            ),
        ])
    }

    #[test]
    fn unstage_paths_leaves_a_glob_matching_sibling_staged() {
        let temp = tempfile::tempdir().expect("scratch dir");
        let vault = temp.path();
        git(vault, &["init", "-q"]);
        git(vault, &["config", "user.email", "t@t"]);
        git(vault, &["config", "user.name", "t"]);
        fs::write(vault.join("What is Rust?.md"), "old named\n")
            .expect("named note");
        fs::write(vault.join("What is RustX.md"), "old sibling\n")
            .expect("sibling note");
        git(vault, &["add", "-A"]);
        git(vault, &["commit", "-qm", "init"]);
        fs::write(vault.join("What is Rust?.md"), "new named\n")
            .expect("edit named note");
        fs::write(vault.join("What is RustX.md"), "new sibling\n")
            .expect("edit sibling note");
        git(vault, &["add", "-A"]);

        let report = unstage_paths(
            vault,
            &ob::child_env(),
            &[PathBuf::from("What is Rust?.md")],
        );

        assert_eq!(report, "", "unstage succeeds");
        assert_eq!(
            git_lines(vault, &["diff", "--cached", "--name-only"]),
            vec!["What is RustX.md".to_string()],
            "unstaging the question-mark filename must not unstage its glob sibling"
        );
    }

    fn one_file_plan(before: &str, after: &str) -> Vec<FileRewrite> {
        vec![FileRewrite {
            path: "note.md".to_string(),
            before_contents: Some(before.to_string()),
            after_contents: after.to_string(),
            trash: false,
        }]
    }

    fn ok_hooks(
        verify: impl FnOnce() -> Result<(), String> + 'static,
    ) -> (ReadyPlan<()>, std::rc::Rc<std::cell::Cell<bool>>) {
        let committed = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = std::rc::Rc::clone(&committed);
        let plan = ReadyPlan {
            files: one_file_plan("hello\n", "hello world\n"),
            subject: "test: rewrite".to_string(),
            post_write: Box::new(|| Ok(Vec::new())),
            verify: Box::new(verify),
            on_committed: Box::new(move || {
                flag.set(true);
            }),
            context: (),
        };
        (plan, committed)
    }

    fn commit_count(vault: &Path) -> usize {
        git_lines(vault, &["rev-list", "--count", "HEAD"])
            .first()
            .and_then(|line| line.parse().ok())
            .unwrap_or(usize::MAX)
    }

    #[test]
    fn offline_run_writes_files_and_makes_one_commit() {
        let (_temp, vault, _guard) = scratch_vault("txn-ok");
        let child_env = ob::ChildEnv::new();
        let (plan, committed) = ok_hooks(|| Ok(()));
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(plan),
        )
        .expect("offline run commits");
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).expect("note"),
            "hello world\n"
        );
        assert_eq!(commit_count(&vault), 2);
        assert_eq!(outcome.subject, "test: rewrite");
        assert!(!outcome.sha.is_empty());
        assert_eq!(
            git_lines(&vault, &["log", "-1", "--format=%s"]),
            vec!["test: rewrite".to_string()]
        );
        assert_eq!(outcome.sync_pre, "skipped");
        assert_eq!(outcome.sync_post, "skipped");
        assert!(outcome.post_sync_warning.is_none());
        assert!(outcome.dirty_warning.is_none());
        assert!(committed.get(), "on_committed ran");
    }

    fn rewrite_plan(files: Vec<FileRewrite>) -> ReadyPlan<()> {
        ReadyPlan {
            files,
            subject: "test: rewrite".to_string(),
            post_write: Box::new(|| Ok(Vec::new())),
            verify: Box::new(|| Ok(())),
            on_committed: Box::new(|| {}),
            context: (),
        }
    }

    #[test]
    fn agent_rewrites_that_add_request_tags_refuse_before_any_write() {
        let (temp, vault, _guard) = scratch_vault("txn-agent");
        let config = temp.path().join("agent-config.yml");
        fs::write(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n")
            .expect("config");
        let agent = |name: Option<&'static str>| {
            TestEnvGuard::set(&[
                ("BOB_CONFIG_FILE", Some(config.as_os_str())),
                ("BOB_TEST_AGENT_NAME", name.map(OsStr::new)),
                ("HOSTNAME", Some(OsStr::new("apollo"))),
            ])
        };
        let child_env = ob::ChildEnv::new();
        let tagged = "- [ ] #task Fix #agent_research ^fix\n";
        {
            let _env = agent(Some("worker.7"));
            // An added family tag refuses before the intent, write, or
            // commit, with the teaching message.
            let failure =
                run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
                    Ok(rewrite_plan(one_file_plan("hello\n", tagged)))
                })
                .expect_err("agent refuses");
            assert_eq!(failure.code, "agent_request_refused");
            assert_eq!(
                failure.message,
                "agents cannot request agents — ask Bryan to add `#agent_research`"
            );
            assert_eq!(
                fs::read_to_string(vault.join("note.md")).unwrap(),
                "hello\n"
            );
            assert_eq!(commit_count(&vault), 1);
            assert!(!has_pending(&vault).unwrap_or(true));

            // An unrelated rewrite still commits for an agent.
            run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
                Ok(rewrite_plan(one_file_plan("hello\n", "hello world\n")))
            })
            .expect("unrelated rewrite commits");
            assert_eq!(commit_count(&vault), 2);
        }
        // Bryan's own rewrite adds the tag.
        {
            let _env = agent(None);
            run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
                Ok(rewrite_plan(one_file_plan("hello world\n", tagged)))
            })
            .expect("human rewrite commits");
        }
        let _env = agent(Some("worker.7"));
        // Moving the tagged task into a created note, then trashing the
        // old one, adds nothing; neither does removing the tag.
        run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
            Ok(rewrite_plan(vec![
                FileRewrite {
                    path: "moved.md".to_string(),
                    before_contents: None,
                    after_contents: tagged.to_string(),
                    trash: false,
                },
                FileRewrite {
                    path: "note.md".to_string(),
                    before_contents: Some(tagged.to_string()),
                    after_contents: String::new(),
                    trash: true,
                },
            ]))
        })
        .expect("move commits");
        run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
            Ok(rewrite_plan(vec![FileRewrite {
                path: "moved.md".to_string(),
                before_contents: Some(tagged.to_string()),
                after_contents: "- [ ] #task Fix ^fix\n".to_string(),
                trash: false,
            }]))
        })
        .expect("tag removal commits");
    }

    #[test]
    fn agent_rewrites_protect_task_sase_blocks_across_create_rewrite_and_trash()
    {
        let (_temp, vault, _guard) = scratch_vault("txn-sase-blocks");
        let config = _temp.path().join("agent-config.yml");
        fs::write(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n")
            .expect("write config");
        let child_env = ob::ChildEnv::new();
        let make_plan = |files: Vec<FileRewrite>| ReadyPlan {
            files,
            subject: "test: sase-blocks".to_string(),
            post_write: Box::new(|| Ok(Vec::new())),
            verify: Box::new(|| Ok(())),
            on_committed: Box::new(|| {}),
            context: (),
        };
        let recipe =
            "- [ ] #task Deploy ^dep\n\t```sase\n\techo recipe_secret\n\t```\n";
        let edited =
            "- [ ] #task Deploy ^dep\n\t```sase\n\techo edited_secret\n\t```\n";

        {
            let _agent = TestEnvGuard::set(&[
                ("BOB_CONFIG_FILE", Some(config.as_os_str())),
                ("BOB_TEST_AGENT_NAME", Some(OsStr::new("worker.7"))),
            ]);
            // Agent creation with a `sase` block refuses before touching disk or git.
            let err =
                run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
                    Ok(make_plan(vec![FileRewrite {
                        path: "created.md".to_string(),
                        before_contents: None,
                        after_contents: recipe.to_string(),
                        trash: false,
                    }]))
                })
                .expect_err("agent create sase block refuses");
            assert_eq!(err.code, "agent_request_refused", "{err:?}");
            assert!(err.message.contains("`sase` block"), "{err:?}");
            assert!(!err.message.contains("recipe_secret"), "{err:?}");
            assert!(!vault.join("created.md").exists());
            assert_eq!(commit_count(&vault), 1);
        }

        // Human seeds the recipe note.
        {
            let _human = TestEnvGuard::set(&[
                ("BOB_CONFIG_FILE", Some(config.as_os_str())),
                ("BOB_TEST_AGENT_NAME", None),
            ]);
            run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
                Ok(make_plan(one_file_plan("hello\n", recipe)))
            })
            .expect("human creates recipe");
        }
        assert_eq!(commit_count(&vault), 2);

        let _agent = TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_TEST_AGENT_NAME", Some(OsStr::new("worker.7"))),
        ]);
        // Editing the recipe in place refuses with zero commits/disk writes.
        let err =
            run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
                Ok(make_plan(one_file_plan(recipe, edited)))
            })
            .expect_err("agent edit sase block refuses");
        assert_eq!(err.code, "agent_request_refused", "{err:?}");
        assert!(
            err.message.contains("modify a task `sase` block"),
            "{err:?}"
        );
        assert!(!err.message.contains("edited_secret"), "{err:?}");
        assert_eq!(fs::read_to_string(vault.join("note.md")).unwrap(), recipe);
        assert_eq!(commit_count(&vault), 2);

        // Uncompensated trash of the recipe refuses.
        let err =
            run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
                Ok(make_plan(vec![FileRewrite {
                    path: "note.md".to_string(),
                    before_contents: Some(recipe.to_string()),
                    after_contents: String::new(),
                    trash: true,
                }]))
            })
            .expect_err("agent trash recipe refuses");
        assert_eq!(err.code, "agent_request_refused", "{err:?}");
        assert!(
            err.message.contains("remove a task `sase` block"),
            "{err:?}"
        );
        assert!(vault.join("note.md").exists());
        assert_eq!(commit_count(&vault), 2);

        // Exact cross-file move (create + trash) commits cleanly under agent signature.
        run(&vault, &child_env, COMMAND, SUBJECT, true, false, || {
            Ok(make_plan(vec![
                FileRewrite {
                    path: "moved.md".to_string(),
                    before_contents: None,
                    after_contents: recipe.to_string(),
                    trash: false,
                },
                FileRewrite {
                    path: "note.md".to_string(),
                    before_contents: Some(recipe.to_string()),
                    after_contents: String::new(),
                    trash: true,
                },
            ]))
        })
        .expect("agent move commits");
        assert_eq!(fs::read_to_string(vault.join("moved.md")).unwrap(), recipe);
        assert!(!vault.join("note.md").exists());
        assert_eq!(commit_count(&vault), 3);
    }

    #[test]
    fn create_writes_a_missing_file_and_restore_removes_it() {
        let (_temp, vault, _guard) = scratch_vault("txn-create");
        let child_env = ob::ChildEnv::new();
        let created = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = std::rc::Rc::clone(&created);
        let plan = ReadyPlan {
            files: vec![FileRewrite {
                path: "2026/2026-W45.md".to_string(),
                before_contents: None,
                after_contents: "scaffold\n".to_string(),
                trash: false,
            }],
            subject: "test: create".to_string(),
            post_write: Box::new(|| Ok(Vec::new())),
            verify: Box::new(|| Ok(())),
            on_committed: Box::new(move || {
                flag.set(true);
            }),
            context: (),
        };
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(plan),
        )
        .expect("create commits");
        assert_eq!(
            fs::read_to_string(vault.join("2026/2026-W45.md"))
                .expect("created"),
            "scaffold\n"
        );
        assert_eq!(outcome.subject, "test: create");
        assert!(created.get(), "on_committed ran");

        let plan = ReadyPlan {
            files: vec![FileRewrite {
                path: "2026/2026-W46.md".to_string(),
                before_contents: None,
                after_contents: "lost\n".to_string(),
                trash: false,
            }],
            subject: "test: create-fail".to_string(),
            post_write: Box::new(|| Ok(Vec::new())),
            verify: Box::new(|| Err("injected".to_string())),
            on_committed: Box::new(|| {}),
            context: (),
        };
        let failure = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(plan),
        )
        .expect_err("verify failure rolls back a create");
        assert_eq!(failure.code, "verify_failed");
        assert!(
            !vault.join("2026/2026-W46.md").exists(),
            "failed create is removed on restore"
        );
    }

    #[test]
    fn create_is_stale_when_the_target_appears() {
        let (_temp, vault, _guard) = scratch_vault("txn-create-stale");
        let child_env = ob::ChildEnv::new();
        let target = vault.join("new.md");
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || {
                fs::write(&target, "concurrent\n").expect("concurrent create");
                Ok(ReadyPlan {
                    files: vec![FileRewrite {
                        path: "new.md".to_string(),
                        before_contents: None,
                        after_contents: "planned\n".to_string(),
                        trash: false,
                    }],
                    subject: "test: create-stale".to_string(),
                    post_write: Box::new(|| Ok(Vec::new())),
                    verify: Box::new(|| Ok(())),
                    on_committed: Box::new(|| {}),
                    context: (),
                })
            },
        );
        let failure = outcome.expect_err("appearing create is stale");
        assert_eq!(failure.code, "stale_note");
        assert_eq!(
            fs::read_to_string(vault.join("new.md")).expect("kept"),
            "concurrent\n"
        );
        assert_eq!(commit_count(&vault), 1);
    }

    #[test]
    fn stale_note_aborts_before_writing() {
        let (_temp, vault, _guard) = scratch_vault("txn-stale");
        let child_env = ob::ChildEnv::new();
        let note = vault.join("note.md");
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || {
                // A concurrent writer lands between planning and the
                // snapshot/stale check.
                fs::write(&note, "concurrent edit\n").expect("concurrent");
                let (plan, _) = ok_hooks(|| Ok(()));
                Ok(ReadyPlan {
                    files: one_file_plan("hello\n", "hello world\n"),
                    ..plan
                })
            },
        );
        let failure = outcome.expect_err("stale aborts");
        assert_eq!(failure.code, "stale_note");
        assert!(failure.message.contains("note.md"), "{}", failure.message);
        assert!(
            failure
                .hint
                .as_deref()
                .unwrap_or("")
                .contains("bob types rename"),
            "{:?}",
            failure.hint
        );
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).expect("note"),
            "concurrent edit\n",
            "aborted run writes nothing"
        );
        assert_eq!(commit_count(&vault), 1, "aborted run commits nothing");
    }

    #[test]
    fn per_file_stale_rolls_back_earlier_writes() {
        let (_temp, _state, vault, _guard) =
            scratch_vault_isolated("txn-per-file-stale");
        seed_and_commit(&vault, "a.md", "a before\n");
        seed_and_commit(&vault, "b.md", "b before\n");
        let plan = rewrite_plan(vec![
            FileRewrite {
                path: "a.md".to_string(),
                before_contents: Some("a before\n".to_string()),
                after_contents: "a after\n".to_string(),
                trash: false,
            },
            FileRewrite {
                path: "b.md".to_string(),
                before_contents: Some("b before\n".to_string()),
                after_contents: "b after\n".to_string(),
                trash: false,
            },
        ]);
        // Concurrent Obsidian save lands on B after the bulk check.
        let b = vault.join("b.md");
        guarded::set_meanwhile(FaultPoint::BeforeWrite(1), move || {
            fs::write(&b, "b concurrent\n").expect("concurrent");
        });
        let failure = run(
            &vault,
            &ob::ChildEnv::new(),
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(plan),
        )
        .expect_err("stale B aborts");
        set_crash_at(None);
        assert_eq!(failure.code, "stale_note");
        assert_eq!(
            failure.message,
            "b.md changed since planning; retry the rename"
        );
        let hint = failure.hint.as_deref().unwrap_or("");
        assert!(hint.contains("bob types rename"), "{hint:?}");
        assert!(!hint.contains('{'), "literal placeholder leaked: {hint:?}");
        assert_eq!(
            fs::read_to_string(vault.join("a.md")).expect("a"),
            "a before\n",
            "earlier write is rolled back"
        );
        assert_eq!(
            fs::read_to_string(vault.join("b.md")).expect("b"),
            "b concurrent\n",
            "concurrent bytes are kept"
        );
        assert!(!has_pending(&vault).expect("intent state"));
    }

    #[test]
    fn a_failed_trash_rolls_back_earlier_writes() {
        let (_temp, _state, vault, _guard) =
            scratch_vault_isolated("txn-trash-fails");
        seed_and_commit(&vault, "old.md", "old\n");
        let mut plan = trash_plan("old.md", "old\n", "test: trash");
        plan.files
            .insert(0, one_file_plan("hello\n", "changed\n").remove(0));
        // The trash folder is gone by the time the file should move there.
        let trash = vault.join(".trash");
        guarded::set_meanwhile(FaultPoint::BeforeWrite(1), move || {
            fs::remove_dir(&trash).expect("remove the empty trash");
        });
        let failure = run(
            &vault,
            &ob::ChildEnv::new(),
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(plan),
        )
        .expect_err("the trash move fails");
        set_crash_at(None);
        assert_eq!(failure.code, "verify_failed");
        assert!(
            failure.message.starts_with("could not trash old.md"),
            "{}",
            failure.message
        );
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).expect("note"),
            "hello\n",
            "the earlier write is rolled back"
        );
        assert!(vault.join("old.md").exists());
        assert_eq!(commit_count(&vault), 2);
    }

    #[test]
    fn verify_failure_restores_before_images() {
        let (_temp, vault, _guard) = scratch_vault("txn-verify");
        let child_env = ob::ChildEnv::new();
        let (plan, committed) = ok_hooks(|| Err("boom".to_string()));
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(plan),
        );
        let failure = outcome.expect_err("verify failure aborts");
        assert_eq!(failure.code, "verify_failed");
        assert!(failure.message.contains("boom"), "{}", failure.message);
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).expect("note"),
            "hello\n",
            "verify failure rolls the file back"
        );
        assert_eq!(commit_count(&vault), 1, "verify failure commits nothing");
        assert!(!committed.get(), "on_committed never ran");
    }

    #[test]
    fn offline_dirty_paths_refuse() {
        let (_temp, vault, _guard) = scratch_vault("txn-dirty");
        fs::write(vault.join("note.md"), "hello\nuncommitted\n")
            .expect("dirty");
        let child_env = ob::ChildEnv::new();
        // The planner reads the dirty files, so before-images match the
        // dirty disk state and the run reaches the dirty-path refusal.
        let plan = ReadyPlan {
            files: one_file_plan("hello\nuncommitted\n", "hello world\n"),
            subject: "test: rewrite".to_string(),
            post_write: Box::new(|| Ok(Vec::new())),
            verify: Box::new(|| Ok(())),
            on_committed: Box::new(|| {}),
            context: (),
        };
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(plan),
        );
        let failure = outcome.expect_err("dirty offline refuses");
        assert_eq!(failure.code, "dirty_paths");
        assert!(failure.message.contains("note.md"), "{}", failure.message);
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).expect("note"),
            "hello\nuncommitted\n",
            "refused run writes nothing"
        );
        assert_eq!(commit_count(&vault), 1, "refused run commits nothing");
    }

    #[test]
    fn lock_busy_when_maintenance_lock_held() {
        let (temp, vault, _guard) = scratch_vault("txn-lock");
        // Hold the same lock file run() waits on: the guard above pinned
        // BOB_VAULT_SYNC_LOCK_FILE to it for this thread, and run() reads
        // that override in-process.
        let held = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(temp.path().join("txn-lock.lock"))
            .expect("open lock");
        fs2::FileExt::try_lock_exclusive(&held).expect("take lock");
        let child_env = ob::ChildEnv::new();
        let (plan, _) = ok_hooks(|| Ok(()));
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            true,
            move || Ok(plan),
        );
        let failure = outcome.expect_err("held lock refuses");
        assert_eq!(failure.code, "lock_busy");
        assert_eq!(commit_count(&vault), 1, "locked run commits nothing");
    }

    #[test]
    fn not_a_worktree_refuses() {
        let temp = tempfile::tempdir().expect("scratch dir");
        let vault = temp.path().join("plain");
        fs::create_dir_all(&vault).expect("plain dir");
        let lock = temp.path().join("txn-plain.lock");
        let _guard = TestEnvGuard::set(&[(
            "BOB_VAULT_SYNC_LOCK_FILE",
            Some(lock.as_os_str()),
        )]);
        let child_env = ob::ChildEnv::new();
        let (plan, _) = ok_hooks(|| Ok(()));
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(plan),
        );
        let failure = outcome.expect_err("plain dir refuses");
        assert_eq!(failure.code, "not_a_worktree");
        assert!(
            failure.message.contains("theme renames"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn online_presync_failure_maps_to_sync_failed() {
        let (_temp, vault, _guard) = scratch_vault("txn-presync");
        // No origin remote: the pre-sync cycle fails fast with no network.
        let _sync = sync_env(&vault);
        let child_env = ob::ChildEnv::new();
        let (plan, _) = ok_hooks(|| Ok(()));
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            false,
            true,
            move || Ok(plan),
        );
        let failure = outcome.expect_err("pre-sync failure aborts");
        assert_eq!(failure.code, "sync_failed");
        assert!(
            failure.message.starts_with("pre-sync failed:"),
            "{}",
            failure.message
        );
        assert_eq!(commit_count(&vault), 1, "failed pre-sync commits nothing");
    }

    #[test]
    fn online_postsync_failure_reports_sync_pending() {
        let (_temp, vault, _guard) = scratch_vault("txn-postsync");
        // A local bare origin lets the pre-sync succeed with no network.
        let bare = _temp.path().join("origin.git");
        let status = std::process::Command::new("git")
            .arg("init")
            .arg("--bare")
            .arg("-q")
            .arg(&bare)
            .status()
            .expect("git init --bare runs");
        assert!(status.success());
        git(
            &vault,
            &["remote", "add", "origin", &bare.to_string_lossy()],
        );
        let _sync = sync_env(&vault);
        let child_env = ob::ChildEnv::new();
        // Break the remote after the pre-sync so only the post-sync fails;
        // the rename itself is still committed. The hook runs in-process on
        // this thread, so it uses the captured vault path (thread-local env
        // overrides never reach child processes).
        let hook_vault = vault.clone();
        let (plan, committed) = ok_hooks(move || {
            git(&hook_vault, &["remote", "remove", "origin"]);
            Ok(())
        });
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            false,
            true,
            move || Ok(plan),
        )
        .expect("post-sync failure still commits");
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).expect("note"),
            "hello world\n"
        );
        assert_eq!(commit_count(&vault), 2, "rename committed");
        assert!(committed.get(), "on_committed ran");
        assert_eq!(outcome.sync_pre, "ok");
        assert_eq!(outcome.sync_post, "failed");
        let warning = outcome.post_sync_warning.expect("sync-pending warning");
        assert!(warning.contains("run bob vault-sync"), "{warning}");
    }

    /// Scratch vault with an isolated state dir, so intent journals never
    /// touch the real `~/.local/state`.
    fn scratch_vault_isolated(
        tag: &str,
    ) -> (tempfile::TempDir, tempfile::TempDir, PathBuf, TestEnvGuard) {
        let temp = tempfile::tempdir().expect("scratch dir");
        let vault = temp.path().join("vault");
        fs::create_dir_all(&vault).expect("vault dir");
        git(&vault, &["init", "-q"]);
        git(&vault, &["config", "user.email", "t@t"]);
        git(&vault, &["config", "user.name", "t"]);
        fs::write(vault.join("note.md"), "hello\n").expect("seed note");
        git(&vault, &["add", "-A"]);
        git(&vault, &["commit", "-qm", "init"]);
        let lock = temp.path().join(format!("{tag}.lock"));
        let state = tempfile::tempdir().expect("state dir");
        let guard = TestEnvGuard::set(&[
            ("BOB_VAULT_SYNC_LOCK_FILE", Some(lock.as_os_str())),
            ("XDG_STATE_HOME", Some(state.path().as_os_str())),
        ]);
        (temp, state, vault, guard)
    }

    fn trash_plan(path: &str, before: &str, subject: &str) -> ReadyPlan<()> {
        ReadyPlan {
            files: vec![FileRewrite {
                path: path.to_string(),
                before_contents: Some(before.to_string()),
                after_contents: String::new(),
                trash: true,
            }],
            subject: subject.to_string(),
            post_write: Box::new(|| Ok(Vec::new())),
            verify: Box::new(|| Ok(())),
            on_committed: Box::new(|| {}),
            context: (),
        }
    }

    fn seed_and_commit(vault: &Path, name: &str, contents: &str) {
        fs::write(vault.join(name), contents).expect("seed file");
        git(vault, &["add", "-A"]);
        git(vault, &["commit", "-qm", "seed"]);
    }

    #[test]
    fn trash_moves_file_and_commit_stages_deletion() {
        let (_temp, _state, vault, _guard) =
            scratch_vault_isolated("txn-trash");
        seed_and_commit(&vault, "old.md", "old\n");
        let child_env = ob::ChildEnv::new();
        let outcome = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(trash_plan("old.md", "old\n", "test: trash")),
        )
        .expect("trash commits");
        assert!(
            !vault.join("old.md").exists(),
            "trashed path is gone from the vault"
        );
        assert_eq!(
            fs::read_to_string(vault.join(".trash/old.md"))
                .expect("trash copy"),
            "old\n"
        );
        assert!(
            git_lines(
                &vault,
                &["diff-tree", "--no-commit-id", "--name-status", "-r", "HEAD"]
            )
            .iter()
            .any(|line| line == "D\told.md"),
            "the commit stages the deletion"
        );
        assert!(outcome.recovery_warning.is_none());
        assert!(
            recover_pending(&vault, &child_env)
                .expect("no pending intent")
                .is_none(),
            "the intent is removed after the commit"
        );
    }

    #[test]
    fn trash_collision_uses_obsidian_suffix() {
        let (_temp, _state, vault, _guard) =
            scratch_vault_isolated("txn-trash-suffix");
        fs::create_dir_all(vault.join(".trash")).expect("trash dir");
        fs::write(vault.join(".trash/old.md"), "other\n").expect("squatter");
        seed_and_commit(&vault, "old.md", "old\n");
        let child_env = ob::ChildEnv::new();
        run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(trash_plan("old.md", "old\n", "test: trash")),
        )
        .expect("trash commits");
        assert!(!vault.join("old.md").exists());
        assert_eq!(
            fs::read_to_string(vault.join(".trash/old 2.md"))
                .expect("trash copy"),
            "old\n",
            "a colliding trash name gains an Obsidian suffix"
        );
        assert_eq!(
            fs::read_to_string(vault.join(".trash/old.md")).expect("squatter"),
            "other\n",
            "the colliding trash copy is left alone"
        );
    }

    #[test]
    fn trash_rolls_back_when_verify_fails() {
        let (_temp, _state, vault, _guard) =
            scratch_vault_isolated("txn-trash-rollback");
        seed_and_commit(&vault, "old.md", "old\n");
        let child_env = ob::ChildEnv::new();
        let plan = ReadyPlan {
            files: vec![
                FileRewrite {
                    path: "note.md".to_string(),
                    before_contents: Some("hello\n".to_string()),
                    after_contents: "hello world\n".to_string(),
                    trash: false,
                },
                FileRewrite {
                    path: "old.md".to_string(),
                    before_contents: Some("old\n".to_string()),
                    after_contents: String::new(),
                    trash: true,
                },
            ],
            subject: "test: trash-rollback".to_string(),
            post_write: Box::new(|| Ok(Vec::new())),
            verify: Box::new(|| Err("boom".to_string())),
            on_committed: Box::new(|| {}),
            context: (),
        };
        let failure = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || Ok(plan),
        )
        .expect_err("verify failure rolls back");
        assert_eq!(failure.code, "verify_failed");
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).expect("note"),
            "hello\n",
            "the rewrite is restored"
        );
        assert_eq!(
            fs::read_to_string(vault.join("old.md")).expect("trashed"),
            "old\n",
            "the trashed file moves back"
        );
        assert!(
            !vault.join(".trash/old.md").exists(),
            "the trash copy moves back"
        );
        assert!(
            recover_pending(&vault, &child_env)
                .expect("no pending intent")
                .is_none(),
            "a rolled-back run leaves no intent"
        );
    }

    #[test]
    fn crash_at_every_write_point_recovers_before_state() {
        for k in 0..=3 {
            let (_temp, _state, vault, _guard) =
                scratch_vault_isolated(&format!("txn-crash-{k}"));
            seed_and_commit(&vault, "a.md", "a before\n");
            seed_and_commit(&vault, "c.md", "c before\n");
            let child_env = ob::ChildEnv::new();
            set_crash_at(Some(FaultPoint::BeforeWrite(k)));
            let failure = run(
                &vault,
                &child_env,
                COMMAND,
                SUBJECT,
                true,
                false,
                move || {
                    Ok(ReadyPlan {
                        files: vec![
                            FileRewrite {
                                path: "a.md".to_string(),
                                before_contents: Some("a before\n".to_string()),
                                after_contents: "a after\n".to_string(),
                                trash: false,
                            },
                            FileRewrite {
                                path: "b.md".to_string(),
                                before_contents: None,
                                after_contents: "b after\n".to_string(),
                                trash: false,
                            },
                            FileRewrite {
                                path: "c.md".to_string(),
                                before_contents: Some("c before\n".to_string()),
                                after_contents: String::new(),
                                trash: true,
                            },
                        ],
                        subject: "test: crash".to_string(),
                        post_write: Box::new(|| Ok(Vec::new())),
                        verify: Box::new(|| Ok(())),
                        on_committed: Box::new(|| {}),
                        context: (),
                    })
                },
            )
            .expect_err("injected crash aborts");
            set_crash_at(None);
            assert_eq!(failure.code, "crash_injected", "k = {k}");
            let notice = recover_pending(&vault, &child_env)
                .expect("recovery runs")
                .expect("a crashed rewrite rolls back");
            assert!(notice.contains("rolled back"), "{notice}");
            assert_eq!(
                fs::read_to_string(vault.join("a.md")).expect("a"),
                "a before\n",
                "k = {k}: the rewrite is restored"
            );
            assert!(
                !vault.join("b.md").exists(),
                "k = {k}: the create is removed"
            );
            assert_eq!(
                fs::read_to_string(vault.join("c.md")).expect("c"),
                "c before\n",
                "k = {k}: the trashed file moves back"
            );
            assert!(
                !vault.join(".trash/c.md").exists(),
                "k = {k}: no trash copy remains"
            );
            assert_eq!(commit_count(&vault), 3, "k = {k}: nothing committed");
            assert!(
                recover_pending(&vault, &child_env)
                    .expect("intent cleared")
                    .is_none(),
                "k = {k}: recovery clears the intent"
            );
        }
    }

    #[test]
    fn file_edited_after_crash_refuses_recovery_pending() {
        let (_temp, _state, vault, _guard) =
            scratch_vault_isolated("txn-crash-diverged");
        seed_and_commit(&vault, "a.md", "a before\n");
        let child_env = ob::ChildEnv::new();
        set_crash_at(Some(FaultPoint::BeforeWrite(2)));
        let failure = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || {
                Ok(ReadyPlan {
                    files: vec![
                        FileRewrite {
                            path: "a.md".to_string(),
                            before_contents: Some("a before\n".to_string()),
                            after_contents: "a after\n".to_string(),
                            trash: false,
                        },
                        FileRewrite {
                            path: "b.md".to_string(),
                            before_contents: None,
                            after_contents: "b after\n".to_string(),
                            trash: false,
                        },
                    ],
                    subject: "test: crash-diverged".to_string(),
                    post_write: Box::new(|| Ok(Vec::new())),
                    verify: Box::new(|| Ok(())),
                    on_committed: Box::new(|| {}),
                    context: (),
                })
            },
        )
        .expect_err("injected crash aborts");
        set_crash_at(None);
        assert_eq!(failure.code, "crash_injected");
        // An editor saves over the crashed after-image: neither image matches.
        fs::write(vault.join("a.md"), "tampered\n").expect("tamper");
        let failure = recover_pending(&vault, &child_env)
            .expect_err("diverged recovery refuses");
        assert_eq!(failure.code, "recovery_pending");
        assert!(failure.message.contains("a.md"), "{}", failure.message);
        assert!(failure.message.contains("manifest"), "{}", failure.message);
        assert!(
            failure.hint.as_deref().unwrap_or("").contains("vault-sync"),
            "{:?}",
            failure.hint
        );
        assert_eq!(
            fs::read_to_string(vault.join("a.md")).expect("tampered"),
            "tampered\n",
            "refused recovery touches nothing"
        );
        assert_eq!(
            fs::read_to_string(vault.join("b.md")).expect("created"),
            "b after\n",
            "refused recovery touches nothing"
        );
    }

    #[test]
    fn crash_after_commit_only_removes_intent() {
        let (_temp, _state, vault, _guard) =
            scratch_vault_isolated("txn-crash-committed");
        let child_env = ob::ChildEnv::new();
        set_crash_at(Some(FaultPoint::Recorded));
        let failure = run(
            &vault,
            &child_env,
            COMMAND,
            SUBJECT,
            true,
            false,
            move || {
                let (plan, _) = ok_hooks(|| Ok(()));
                Ok(plan)
            },
        )
        .expect_err("injected crash aborts");
        set_crash_at(None);
        assert_eq!(failure.code, "crash_injected");
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).expect("note"),
            "hello world\n",
            "the committed write stays"
        );
        assert_eq!(commit_count(&vault), 2, "the commit landed");
        assert!(
            recover_pending(&vault, &child_env)
                .expect("recovery runs")
                .is_none(),
            "a crash after the commit only removes the intent"
        );
        assert_eq!(
            fs::read_to_string(vault.join("note.md")).expect("note"),
            "hello world\n",
            "recovery changes nothing"
        );
        assert_eq!(commit_count(&vault), 2, "recovery commits nothing");
    }
}
